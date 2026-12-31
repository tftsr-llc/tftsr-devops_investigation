//! The steps of one collection on a Linux or macOS target: identify, upload,
//! verify, run, download, remove. Everything the target says is untrusted.

use super::artifacts::{self, Collection};
use super::binaries::{Collector, Platform};
use std::io::Write;
use std::time::Duration;

/// How long the collector may run.
const COLLECT_SECONDS: u64 = 900;
/// For the short commands around it.
const STEP: Duration = Duration::from_secs(60);
const SYSTEM_PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";
const TEMP_PREFIX: &str = "/tmp/trcaa.";

pub struct Output {
    pub status: i32,
    pub stdout: String,
}

/// What the runner needs from a connection.
pub trait Remote {
    fn exec(&mut self, command: &str, limit: Duration) -> Result<Output, String>;
    fn upload(&mut self, path: &str, bytes: &[u8]) -> Result<(), String>;
    fn download(&mut self, path: &str, to: &mut dyn Write, max: u64) -> Result<u64, String>;
}

pub struct Request<'a> {
    pub collections: &'a [Collection],
    pub sudo: bool,
    pub max_bytes: u64,
}

#[derive(Debug)]
pub struct Collected {
    pub platform: Platform,
    pub artifacts: Vec<&'static str>,
    pub size: u64,
    /// What the collector exited with. The archive decides success; a non-zero
    /// code is worth showing beside it.
    pub exit_status: i32,
    /// A directory that could not be removed from the target.
    pub leftover: Option<String>,
}

#[derive(Debug)]
pub struct Failure {
    pub message: String,
    pub leftover: Option<String>,
}

fn untouched(message: impl Into<String>) -> Failure {
    Failure {
        message: message.into(),
        leftover: None,
    }
}

fn succeed(remote: &mut dyn Remote, command: &str, what: &str) -> Result<String, String> {
    let output = remote.exec(command, STEP)?;
    if output.status != 0 {
        return Err(format!("Could not {what} (exit {})", output.status));
    }
    Ok(output.stdout)
}

/// The one shape of directory the runner will write to or remove.
fn temp_dir(output: &str) -> Option<&str> {
    let dir = output.strip_suffix('\n').unwrap_or(output);
    let suffix = dir.strip_prefix(TEMP_PREFIX)?;
    (!suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(dir)
}

/// The collector's query. Names and values come from `artifacts` only, and
/// none holds a single quote, so it can be quoted for the shell.
fn query(names: &[&str], output: &str) -> String {
    let list: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
    let settings: Vec<String> = artifacts::parameters(names)
        .iter()
        .map(|p| format!("`{}`=dict({}=\"{}\")", p.artifact, p.name, p.value))
        .collect();
    let args = if settings.is_empty() {
        String::new()
    } else {
        format!("args=dict({}), ", settings.join(", "))
    };
    format!(
        "SELECT * FROM collect(artifacts=[{}], {args}timeout={COLLECT_SECONDS}, output=\"{output}\")",
        list.join(",")
    )
}

pub fn run(
    remote: &mut dyn Remote,
    request: &Request,
    load: impl FnOnce(Platform) -> Result<Collector, String>,
    archive: &mut dyn Write,
) -> Result<Collected, Failure> {
    let uname = succeed(remote, "uname -sm", "identify the system").map_err(untouched)?;
    let platform = Platform::from_uname(&uname)
        .ok_or_else(|| untouched("No collector is shipped for this system"))?;
    let names = artifacts::artifacts_for(request.collections, platform.os());
    if names.is_empty() {
        return Err(untouched("Nothing was chosen to collect"));
    }
    let collector = load(platform).map_err(untouched)?;

    if request.sudo {
        succeed(remote, "sudo -n true", "use sudo without a password").map_err(untouched)?;
    }

    let made = succeed(
        remote,
        &format!("umask 077 && mktemp -d {TEMP_PREFIX}XXXXXX"),
        "create a temporary directory",
    )
    .map_err(untouched)?;
    let dir = temp_dir(&made)
        .ok_or_else(|| untouched("The target returned an unexpected directory name"))?
        .to_string();

    let result = collect(remote, request, &collector, &names, &dir, archive);

    if result.is_err() {
        // It may still be running. Brackets keep the pattern from matching
        // the shell that runs this.
        let sudo = if request.sudo { "sudo -n " } else { "" };
        let _ = remote.exec(&format!("{sudo}pkill -KILL -f '{dir}/[c]ollector'"), STEP);
    }
    // The directory is the login's own, so it can remove it even if sudo stops.
    let removed = if request.sudo {
        remote.exec(&format!("sudo -n rm -rf {dir} || rm -rf {dir}"), STEP)
    } else {
        remote.exec(&format!("rm -rf {dir}"), STEP)
    };
    let leftover = (!matches!(removed, Ok(Output { status: 0, .. }))).then(|| dir.clone());
    match result {
        Ok((size, exit_status)) => Ok(Collected {
            platform,
            artifacts: names,
            size,
            exit_status,
            leftover,
        }),
        Err(message) => Err(Failure { message, leftover }),
    }
}

fn collect(
    remote: &mut dyn Remote,
    request: &Request,
    collector: &Collector,
    names: &[&str],
    dir: &str,
    archive: &mut dyn Write,
) -> Result<(u64, i32), String> {
    let program = format!("{dir}/collector");
    let zip = format!("{dir}/collection.zip");
    remote.upload(&program, &collector.bytes)?;
    // sha256sum on Linux, shasum on macOS.
    let hashed = succeed(
        remote,
        &format!("sha256sum {program} 2>/dev/null || shasum -a 256 {program}"),
        "check the uploaded collector",
    )?;
    if hashed.split_whitespace().next() != Some(collector.sha256.as_str()) {
        return Err("The uploaded collector does not match the one sent".to_string());
    }
    succeed(
        remote,
        &format!("chmod 700 {program}"),
        "start the collector",
    )?;

    let sudo = if request.sudo { "sudo -n " } else { "" };
    // A fixed PATH: some artifacts run programs by name.
    let command = format!(
        "{sudo}env PATH={SYSTEM_PATH} TMPDIR={dir} {program} query '{}' >/dev/null 2>&1",
        query(names, &zip)
    );
    // The exit code is not trusted; the archive is checked instead.
    let ran = remote.exec(&command, Duration::from_secs(COLLECT_SECONDS + 60))?;
    if request.sudo {
        succeed(
            remote,
            &format!("sudo -n chown \"$(id -u)\" {zip}"),
            "read the collection",
        )?;
    }
    let size = remote.download(&zip, archive, request.max_bytes)?;
    Ok((size, ran.status))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::artifacts::Collection;
    use std::cell::RefCell;

    const ZIP_NAME: &str = "results/Linux.Sys.Pslist.json";

    fn result_zip() -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file(ZIP_NAME, zip::write::FileOptions::default())
            .unwrap();
        zip.write_all(b"{}\n").unwrap();
        zip.finish().unwrap().into_inner()
    }

    /// Answers like a target; records every command.
    struct Fake {
        uname: &'static str,
        temp_dir: &'static str,
        hash: String,
        zip: Vec<u8>,
        fail_upload: bool,
        fail_cleanup: bool,
        no_sudo: bool,
        fail_run: bool,
        run_status: i32,
        commands: RefCell<Vec<String>>,
    }

    impl Fake {
        fn linux() -> Self {
            Self {
                uname: "Linux x86_64\n",
                temp_dir: "/tmp/trcaa.Ab12Cd\n",
                hash: collector().sha256,
                zip: result_zip(),
                fail_upload: false,
                fail_cleanup: false,
                no_sudo: false,
                fail_run: false,
                run_status: 0,
                commands: RefCell::default(),
            }
        }
        fn ran(&self, part: &str) -> bool {
            self.commands.borrow().iter().any(|c| c.contains(part))
        }
    }

    impl Remote for Fake {
        fn exec(&mut self, command: &str, _limit: Duration) -> Result<Output, String> {
            self.commands.borrow_mut().push(command.to_string());
            let stdout = if command.starts_with("uname") {
                self.uname.to_string()
            } else if command.contains("mktemp") {
                self.temp_dir.to_string()
            } else if command.contains("sha256") {
                format!("{}  /tmp/trcaa.Ab12Cd/collector\n", self.hash)
            } else {
                String::new()
            };
            if self.fail_run && command.contains("query") {
                return Err("The command took too long".into());
            }
            let denied = self.no_sudo && command.starts_with("sudo") && !command.contains("||");
            let mut status = i32::from(denied || (self.fail_cleanup && command.contains("rm -rf")));
            if command.contains("query") {
                status = self.run_status;
            }
            Ok(Output { status, stdout })
        }
        fn upload(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
            assert_eq!(bytes, b"collector");
            self.commands.borrow_mut().push(format!("upload {path}"));
            if self.fail_upload {
                Err("disk full".into())
            } else {
                Ok(())
            }
        }
        fn download(
            &mut self,
            path: &str,
            to: &mut dyn std::io::Write,
            max: u64,
        ) -> Result<u64, String> {
            self.commands.borrow_mut().push(format!("download {path}"));
            if self.zip.len() as u64 > max {
                return Err("too large".into());
            }
            to.write_all(&self.zip).map_err(|e| e.to_string())?;
            Ok(self.zip.len() as u64)
        }
    }

    fn collector() -> Collector {
        Collector {
            bytes: b"collector".to_vec(),
            sha256: "ab".repeat(32),
        }
    }

    fn go(fake: &mut Fake, sudo: bool, max: u64) -> (Result<Collected, Failure>, Vec<u8>) {
        let mut out = Vec::new();
        let request = Request {
            collections: &[Collection::Processes],
            sudo,
            max_bytes: max,
        };
        let result = run(
            fake,
            &request,
            |p| {
                assert_eq!(p, Platform::LinuxX64);
                Ok(collector())
            },
            &mut out,
        );
        (result, out)
    }

    #[test]
    fn collects_verifies_downloads_and_cleans_up() {
        let mut fake = Fake::linux();
        let (result, out) = go(&mut fake, false, 1 << 20);
        let collected = result.unwrap();
        assert_eq!(out, fake.zip);
        assert_eq!(collected.artifacts, ["Linux.Sys.Pslist"]);
        assert_eq!(collected.leftover, None);
        let commands = fake.commands.borrow();
        let at = |part: &str| commands.iter().position(|c| c.contains(part)).unwrap();
        assert!(at("upload /tmp/trcaa.Ab12Cd/collector") < at("sha256"));
        assert!(at("sha256") < at("query"));
        assert!(at("query") < at("download /tmp/trcaa.Ab12Cd/collection.zip"));
        assert!(at("download") < at("rm -rf /tmp/trcaa.Ab12Cd"));
        assert!(commands[at("query")].contains("PATH=/usr/sbin:/usr/bin:/sbin:/bin"));
        assert!(!commands[at("query")].contains("sudo"));
    }

    #[test]
    fn sudo_is_never_interactive_and_also_cleans_up() {
        let mut fake = Fake::linux();
        go(&mut fake, true, 1 << 20).0.unwrap();
        for command in fake.commands.borrow().iter().filter(|c| c.contains("sudo")) {
            assert!(command.contains("sudo -n "), "{command}");
        }
        assert!(fake.ran("sudo -n rm -rf /tmp/trcaa.Ab12Cd"));
        assert!(fake.ran("sudo -n chown"));
    }

    #[test]
    fn an_upload_that_differs_is_never_run() {
        let mut fake = Fake::linux();
        fake.hash = "cd".repeat(32);
        let error = go(&mut fake, false, 1 << 20).0.unwrap_err();
        assert!(
            error.message.contains("does not match"),
            "{}",
            error.message
        );
        assert!(!fake.ran("query"));
        assert!(fake.ran("rm -rf /tmp/trcaa.Ab12Cd"));
    }

    #[test]
    fn a_failure_still_cleans_up_and_a_failed_cleanup_is_reported() {
        let mut fake = Fake::linux();
        fake.fail_upload = true;
        fake.fail_cleanup = true;
        let error = go(&mut fake, false, 1 << 20).0.unwrap_err();
        assert!(error.message.contains("disk full"));
        assert_eq!(error.leftover.as_deref(), Some("/tmp/trcaa.Ab12Cd"));
    }

    #[test]
    fn an_oversized_archive_is_refused() {
        let mut fake = Fake::linux();
        assert!(go(&mut fake, false, 4).0.is_err());
        assert!(fake.ran("rm -rf"));
    }

    #[test]
    fn a_temp_dir_the_target_made_up_is_never_used() {
        for dir in [
            "/",
            "/tmp/trcaa.x /etc",
            "/tmp/trcaa.$(reboot)",
            "/home/a",
            "",
        ] {
            let mut fake = Fake::linux();
            fake.temp_dir = dir;
            assert!(go(&mut fake, false, 1 << 20).0.is_err(), "{dir}");
            assert!(!fake.ran("rm -rf"), "{dir}");
            assert!(!fake.ran("upload"), "{dir}");
        }
    }

    #[test]
    fn an_unsupported_system_is_left_untouched() {
        let mut fake = Fake::linux();
        fake.uname = "SunOS sun4u\n";
        assert!(go(&mut fake, false, 1 << 20).0.is_err());
        assert!(!fake.ran("mktemp"));
    }

    #[test]
    fn the_query_sets_parameters_per_artifact_and_cannot_break_quoting() {
        let names = ["Linux.Sys.SUID", "Linux.Sys.Crontab"];
        let query = query(&names, "/tmp/trcaa.a/collection.zip");
        assert!(query.contains(r#"artifacts=["Linux.Sys.SUID","Linux.Sys.Crontab"]"#));
        assert!(query.contains("`Linux.Sys.SUID`=dict(GlobExpression="));
        assert!(!query.contains("Crontab`=dict"));
        assert!(!query.contains('\''));
        assert!(query.contains("timeout="));
    }

    #[test]
    fn a_sudo_that_wants_a_password_stops_before_anything_is_written() {
        let mut fake = Fake::linux();
        fake.no_sudo = true;
        let error = go(&mut fake, true, 1 << 20).0.unwrap_err();
        assert!(error.message.contains("sudo"), "{}", error.message);
        assert!(!fake.ran("mktemp"));
        assert!(!fake.ran("upload"));
    }

    #[test]
    fn cleanup_does_not_depend_on_sudo_still_working() {
        let mut fake = Fake::linux();
        go(&mut fake, true, 1 << 20).0.unwrap();
        assert!(fake.ran("sudo -n rm -rf /tmp/trcaa.Ab12Cd || rm -rf /tmp/trcaa.Ab12Cd"));
    }

    #[test]
    fn a_collector_that_did_not_finish_is_stopped() {
        let mut fake = Fake::linux();
        fake.fail_run = true;
        let error = go(&mut fake, false, 1 << 20).0.unwrap_err();
        assert!(error.message.contains("too long"));
        let commands = fake.commands.borrow();
        let at = |part: &str| commands.iter().position(|c| c.contains(part)).unwrap();
        // The brackets keep the pattern from matching the shell that runs it.
        assert!(at("pkill -KILL -f '/tmp/trcaa.Ab12Cd/[c]ollector'") < at("rm -rf"));
    }

    #[test]
    fn the_collectors_exit_code_is_recorded_but_does_not_decide() {
        let mut fake = Fake::linux();
        fake.run_status = 3;
        let collected = go(&mut fake, false, 1 << 20).0.unwrap();
        assert_eq!(collected.exit_status, 3);
        assert_eq!(collected.size, fake.zip.len() as u64);
    }
}
