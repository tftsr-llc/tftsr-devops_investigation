//! One collection from start to record. The caller must have the user's
//! approval. The database is not locked while the target is being worked on.

use super::artifacts::Collection;
use super::binaries::{self, Collector, Platform};
use super::runner::{self, Remote};
use super::{results, ssh, store};
use crate::audit::log::write_audit_event;
use rusqlite::Connection;
use std::io::Seek;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;

pub struct Job<'a> {
    pub issue_id: &'a str,
    pub target_id: &'a str,
    pub collections: &'a [Collection],
    pub reason: &'a str,
    /// `Connect::describe` as the user approved it.
    pub approved: &'a str,
}

fn lock(db: &Mutex<Connection>) -> Result<MutexGuard<'_, Connection>, String> {
    db.lock().map_err(|e| e.to_string())
}

fn audit(conn: &Connection, action: &str, id: &str, details: &str) -> Result<(), String> {
    write_audit_event(conn, action, "evidence_collection", id, details)
        .map_err(|e| format!("Could not record the collection: {e}"))
}

/// Connect over SSH and collect. Blocking: run it off the async runtime.
pub fn run(
    db: &Mutex<Connection>,
    data_dir: &Path,
    binaries_dir: &Path,
    known_hosts: &Path,
    job: &Job,
) -> Result<store::Record, String> {
    let key = crate::integrations::auth::evidence_key()?;
    run_with(
        db,
        data_dir,
        &key,
        job,
        |to| {
            ssh::connect(&to.target, to.jump.as_ref(), known_hosts)
                .map(|remote| Box::new(remote) as Box<dyn Remote>)
                .map_err(|e| e.to_string())
        },
        |platform| binaries::load(binaries_dir, platform),
    )
}

fn run_with(
    db: &Mutex<Connection>,
    data_dir: &Path,
    key: &[u8; 32],
    job: &Job,
    connect: impl FnOnce(&store::Connect) -> Result<Box<dyn Remote>, String>,
    load: impl FnOnce(Platform) -> Result<Collector, String>,
) -> Result<store::Record, String> {
    let names: Vec<&str> = job.collections.iter().map(|c| c.name()).collect();
    let (to, id) = {
        let conn = lock(db)?;
        let to = store::login(&conn, job.target_id)?;
        if to.describe() != job.approved {
            return Err("The target changed after it was approved; try again".into());
        }
        let host = &to.target.config.hostname;
        // The record and its audit entry exist together or not at all.
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let id =
            store::start_collection(&tx, job.issue_id, job.target_id, host, &names, job.reason)?;
        let details = serde_json::json!({ "host": host, "collections": names }).to_string();
        audit(&tx, "evidence_collect_start", &id, &details)?;
        tx.commit().map_err(|e| e.to_string())?;
        (to, id)
    };

    // Collect and encrypt without holding the database.
    let outcome = collect(data_dir, job, &to, connect, load).and_then(|got| {
        store::seal_archive(data_dir, &id, got.archive.path(), key)
            .map(|sealed| (sealed, got.status, got.summary, got.leftover.clone()))
            .map_err(|e| with_leftover(e, got.leftover.as_deref()))
    });
    let conn = lock(db)?;
    let stored = outcome.and_then(|(sealed, status, summary, leftover)| {
        store::finish_collection(&conn, data_dir, &id, &sealed, status, &summary)
            .map_err(|e| with_leftover(e, leftover.as_deref()))
    });
    let details = match &stored {
        Ok(()) => store::collection(&conn, &id)?.summary.unwrap_or_default(),
        Err(error) => {
            let details = serde_json::json!({ "error": error }).to_string();
            store::fail_collection(&conn, &id, &details)?;
            details
        }
    };
    audit(&conn, "evidence_collect_end", &id, &details)?;
    stored?;
    store::collection(&conn, &id)
}

fn with_leftover(error: String, leftover: Option<&str>) -> String {
    match leftover {
        Some(dir) => format!("{error}. Remove {dir} on the target by hand."),
        None => error,
    }
}

struct Got {
    archive: tempfile::NamedTempFile,
    status: &'static str,
    summary: String,
    leftover: Option<String>,
}

/// The plain archive stays in a temporary file that removes itself.
fn collect(
    data_dir: &Path,
    job: &Job,
    to: &store::Connect,
    connect: impl FnOnce(&store::Connect) -> Result<Box<dyn Remote>, String>,
    load: impl FnOnce(Platform) -> Result<Collector, String>,
) -> Result<Got, String> {
    let folder = store::evidence_folder(data_dir)?;
    let mut archive = tempfile::NamedTempFile::new_in(&folder).map_err(|e| e.to_string())?;
    let mut remote = connect(to)?;
    let request = runner::Request {
        collections: job.collections,
        sudo: to.use_sudo,
        max_bytes: MAX_ARCHIVE_BYTES,
    };
    let collected = runner::run(remote.as_mut(), &request, load, &mut archive)
        .map_err(|f| with_leftover(f.message, f.leftover.as_deref()))?;
    let summary = archive
        .rewind()
        .map_err(|e| e.to_string())
        .and_then(|()| results::inspect(archive.as_file(), &collected.artifacts))
        .map_err(|e| with_leftover(e, collected.leftover.as_deref()))?;
    let status = if summary.partial() {
        "partial"
    } else {
        "complete"
    };
    let artifacts: Vec<_> = summary
        .artifacts
        .iter()
        .map(|a| serde_json::json!({ "name": a.name, "rows": a.rows }))
        .collect();
    let summary = serde_json::json!({
        "artifacts": artifacts,
        "permission_denied": summary.permission_denied,
        "exit_status": collected.exit_status,
        "leftover": collected.leftover,
    })
    .to_string();
    Ok(Got {
        archive,
        status,
        summary,
        leftover: collected.leftover,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::runner::Output;
    use std::io::Write as _;
    use std::time::Duration;

    const KEY: [u8; 32] = [5; 32];

    #[derive(Default)]
    struct Fake {
        denied: bool,
        stuck_cleanup: bool,
        broken_zip: bool,
    }

    fn zip_bytes(log: &str) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in [("results/Linux.Sys.Pslist.json", "{}\n"), ("log.json", log)] {
            zip.start_file(name, zip::write::FileOptions::default())
                .unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    impl Remote for Fake {
        fn exec(&mut self, command: &str, _: Duration) -> Result<Output, String> {
            let stdout = if command.starts_with("uname") {
                "Linux x86_64\n".into()
            } else if command.contains("mktemp") {
                "/tmp/trcaa.abc123\n".into()
            } else if command.contains("sha256") {
                format!("{}  x\n", "ab".repeat(32))
            } else {
                String::new()
            };
            let status = i32::from(self.stuck_cleanup && command.contains("rm -rf"));
            Ok(Output { status, stdout })
        }
        fn upload(&mut self, _: &str, _: &[u8]) -> Result<(), String> {
            Ok(())
        }
        fn download(
            &mut self,
            _: &str,
            to: &mut dyn std::io::Write,
            _: u64,
        ) -> Result<u64, String> {
            let bytes = zip_bytes(if self.denied {
                "permission denied\n"
            } else {
                ""
            });
            let bytes = if self.broken_zip {
                b"junk".to_vec()
            } else {
                bytes
            };
            to.write_all(&bytes).map_err(|e| e.to_string())?;
            Ok(bytes.len() as u64)
        }
    }

    struct World {
        db: Mutex<Connection>,
        dir: tempfile::TempDir,
        target: String,
    }

    fn world() -> World {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::migrations::run_migrations(&conn).unwrap();
        conn.execute("INSERT INTO issues (id, title) VALUES ('i1', 't')", [])
            .unwrap();
        let target = store::save_target(
            &conn,
            &store::TargetInput {
                id: None,
                name: "web".into(),
                hostname: "web.example".into(),
                port: 22,
                username: "ops".into(),
                os: "linux".into(),
                key_path: None,
                secret: None,
                secret_kind: None,
                jump_target_id: None,
                use_sudo: false,
            },
        )
        .unwrap();
        World {
            db: Mutex::new(conn),
            dir: tempfile::tempdir().unwrap(),
            target,
        }
    }

    fn approved(world: &World) -> String {
        store::login(&world.db.lock().unwrap(), &world.target)
            .unwrap()
            .describe()
    }

    fn go(world: &World, connect: Result<Fake, String>) -> Result<store::Record, String> {
        let job = Job {
            issue_id: "i1",
            target_id: &world.target,
            collections: &[Collection::Processes],
            reason: "suspicious process",
            approved: &approved(world),
        };
        run_with(
            &world.db,
            world.dir.path(),
            &KEY,
            &job,
            |_| connect.map(|f| Box::new(f) as Box<dyn Remote>),
            |_| {
                Ok(crate::collect::binaries::Collector {
                    bytes: b"c".to_vec(),
                    sha256: "ab".repeat(32),
                })
            },
        )
    }

    fn audit(world: &World) -> Vec<String> {
        let conn = world.db.lock().unwrap();
        let mut statement = conn
            .prepare("SELECT action FROM audit_log ORDER BY rowid")
            .unwrap();
        let rows = statement.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    }

    fn files(world: &World) -> usize {
        std::fs::read_dir(world.dir.path().join("evidence"))
            .map(|d| d.count())
            .unwrap_or(0)
    }

    #[test]
    fn a_collection_is_stored_recorded_and_audited() {
        let world = world();
        let record = go(&world, Ok(Fake::default())).unwrap();
        assert_eq!(record.status, "complete");
        assert_eq!(record.host, "web.example");
        assert!(record.sha256.is_some() && record.size.is_some());
        assert_eq!(record.downloaded_at, None);
        assert!(record.summary.unwrap().contains("Linux.Sys.Pslist"));
        // Only the sealed archive remains: no plain copy.
        assert_eq!(files(&world), 1);
        assert_eq!(
            audit(&world),
            ["evidence_collect_start", "evidence_collect_end"]
        );
    }

    #[test]
    fn missing_access_is_recorded_as_partial() {
        let world = world();
        let record = go(
            &world,
            Ok(Fake {
                denied: true,
                ..Fake::default()
            }),
        )
        .unwrap();
        assert_eq!(record.status, "partial");
    }

    #[test]
    fn a_failed_connection_is_recorded_with_its_reason() {
        let world = world();
        let error = go(&world, Err("Unknown host".into())).unwrap_err();
        assert!(error.contains("Unknown host"));
        let records = store::list_collections(&world.db.lock().unwrap(), "i1").unwrap();
        assert_eq!(records[0].status, "failed");
        assert!(records[0]
            .summary
            .as_deref()
            .unwrap()
            .contains("Unknown host"));
        assert_eq!(files(&world), 0);
        assert_eq!(
            audit(&world),
            ["evidence_collect_start", "evidence_collect_end"]
        );
    }

    #[test]
    fn an_issue_that_does_not_exist_reaches_no_target() {
        let world = world();
        world
            .db
            .lock()
            .unwrap()
            .execute_batch("PRAGMA foreign_keys = ON; DELETE FROM issues")
            .unwrap();
        assert!(go(&world, Ok(Fake::default())).is_err());
    }

    #[test]
    fn a_directory_left_on_the_target_is_reported_even_when_storing_fails() {
        let world = world();
        let error = go(
            &world,
            Ok(Fake {
                stuck_cleanup: true,
                broken_zip: true,
                ..Fake::default()
            }),
        )
        .unwrap_err();
        assert!(error.contains("/tmp/trcaa.abc123"), "{error}");
    }

    #[test]
    fn a_target_changed_after_approval_is_not_touched() {
        let world = world();
        let approved = approved(&world);
        world
            .db
            .lock()
            .unwrap()
            .execute("UPDATE evidence_targets SET use_sudo = 1", [])
            .unwrap();
        let job = Job {
            issue_id: "i1",
            target_id: &world.target,
            collections: &[Collection::Processes],
            reason: "why",
            approved: &approved,
        };
        let outcome = run_with(
            &world.db,
            world.dir.path(),
            &KEY,
            &job,
            |_| panic!("connected to a target nobody approved"),
            |_| Err(String::new()),
        );
        assert!(outcome.unwrap_err().contains("changed"));
        assert!(audit(&world).is_empty());
    }

    /// Needs an SSH server, like the transport's live test.
    #[test]
    #[ignore]
    fn live_collect_store_and_export() {
        let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
        let world = world();
        {
            let conn = world.db.lock().unwrap();
            let id = world.target.clone();
            conn.execute(
                "UPDATE evidence_targets SET hostname = ?2, port = ?3, username = ?4,
                 key_path = ?5, host_key = ?6 WHERE id = ?1",
                rusqlite::params![
                    id,
                    env("TRCAA_SSH_TEST_HOST"),
                    env("TRCAA_SSH_TEST_PORT").parse::<u16>().unwrap(),
                    env("TRCAA_SSH_TEST_USER"),
                    env("TRCAA_SSH_TEST_KEY"),
                    env("TRCAA_SSH_TEST_HOST_KEY"),
                ],
            )
            .unwrap();
        }
        let job = Job {
            issue_id: "i1",
            target_id: &world.target,
            collections: &Collection::ALL,
            reason: "live test",
            approved: &approved(&world),
        };
        let record = run(
            &world.db,
            world.dir.path(),
            Path::new(&env("TRCAA_VELOCIRAPTOR_DIR")),
            Path::new("/nonexistent"),
            &job,
        )
        .unwrap();
        assert_eq!(files(&world), 1);
        let key = crate::integrations::auth::evidence_key().unwrap();
        let mut copy = Vec::new();
        store::export(&world.db, world.dir.path(), &record.id, &mut copy, &key).unwrap();
        assert_eq!(copy.len() as i64, record.size.unwrap());
        assert!(results::list(std::io::Cursor::new(copy)).unwrap().len() > 5);
        println!("{}: {}", record.status, record.summary.unwrap());
    }
}
