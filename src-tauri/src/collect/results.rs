//! Reading a collection archive. Nothing is ever extracted to a path the
//! archive names, and what comes out is untrusted data from the target.

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};

const MAX_ENTRIES: usize = 10_000;
/// Room for the names of `MAX_ENTRIES` files.
const MAX_DIRECTORY_BYTES: u64 = 4 * 1024 * 1024;
/// Uncompressed size read while checking results.
const MAX_SCAN_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_LOG_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct ArtifactResult {
    pub name: String,
    /// `None` when the artifact left no results: skipped or failed.
    pub rows: Option<u64>,
}

#[derive(Debug)]
pub struct Summary {
    pub artifacts: Vec<ArtifactResult>,
    pub permission_denied: bool,
}

impl Summary {
    /// Something asked for is missing or was not readable.
    pub fn partial(&self) -> bool {
        self.permission_denied || self.artifacts.iter().any(|a| a.rows.is_none())
    }
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct Entry {
    pub name: String,
    pub size: u64,
}

fn number(bytes: &[u8]) -> u64 {
    bytes.iter().rev().fold(0, |n, b| n << 8 | u64::from(*b))
}

/// Check the file count and directory size the archive claims. The zip reader
/// reserves memory from them, so this must happen before it sees the archive.
/// The records are looked for the way that reader looks for them.
fn check_directory<R: Read + Seek>(reader: &mut R) -> Result<(), String> {
    let damaged = || "The collection archive cannot be read".to_string();
    let io = |_| damaged();
    let length = reader.seek(SeekFrom::End(0)).map_err(io)?;
    // End record, its longest comment, and the zip64 locator before it.
    let start = length.saturating_sub(22 + u64::from(u16::MAX) + 20);
    reader.seek(SeekFrom::Start(start)).map_err(io)?;
    let mut tail = Vec::new();
    reader
        .take(length - start)
        .read_to_end(&mut tail)
        .map_err(io)?;
    let end = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| tail[i..].starts_with(b"PK\x05\x06"))
        .ok_or_else(damaged)?;
    // Nothing may follow the record: the reader counts from the end of the file
    // when it looks for the zip64 locator.
    if end as u64 + 22 + number(&tail[end + 20..end + 22]) != tail.len() as u64 {
        return Err(damaged());
    }
    let mut entries = number(&tail[end + 10..end + 12]);
    let mut size = number(&tail[end + 12..end + 16]);
    if let Some(at) = end
        .checked_sub(20)
        .filter(|&at| tail[at..].starts_with(b"PK\x06\x07"))
    {
        let offset = number(&tail[at + 8..at + 16]);
        reader.seek(SeekFrom::Start(offset)).map_err(io)?;
        let mut record = [0u8; 56];
        reader.read_exact(&mut record).map_err(io)?;
        if !record.starts_with(b"PK\x06\x06") {
            return Err(damaged());
        }
        entries = number(&record[32..40]);
        size = number(&record[40..48]);
    }
    if entries > MAX_ENTRIES as u64 || size > MAX_DIRECTORY_BYTES {
        return Err("The collection archive has too many files".to_string());
    }
    reader.seek(SeekFrom::Start(0)).map_err(io)?;
    Ok(())
}

fn open<R: Read + Seek>(mut reader: R) -> Result<zip::ZipArchive<R>, String> {
    check_directory(&mut reader)?;
    let mut zip = zip::ZipArchive::new(reader)
        .map_err(|e| format!("The collection archive cannot be read: {e}"))?;
    if zip.len() > MAX_ENTRIES {
        return Err("The collection archive has too many files".to_string());
    }
    // A repeated name would be summed in one place and read once in another.
    let mut names = HashSet::new();
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index).map_err(|e| e.to_string())?;
        if !names.insert(entry.name().to_string()) {
            return Err("The collection archive has two files of the same name".to_string());
        }
    }
    Ok(zip)
}

/// Rows in one result file, read in fixed pieces: a line can be any length.
fn count_rows(mut entry: impl Read, left: &mut u64) -> Result<u64, String> {
    let mut piece = vec![0u8; 64 * 1024];
    let (mut rows, mut open_line) = (0, false);
    loop {
        let read = entry
            .read(&mut piece)
            .map_err(|e| format!("The collection archive is damaged: {e}"))?;
        if read == 0 {
            return Ok(rows + u64::from(open_line));
        }
        *left = left
            .checked_sub(read as u64)
            .ok_or("The collection archive is too large")?;
        rows += piece[..read].iter().filter(|&&b| b == b'\n').count() as u64;
        open_line = piece[read - 1] != b'\n';
    }
}

/// Whether the collector's log reports something it was not allowed to read.
fn log_reports_denial(mut entry: impl Read) -> Result<bool, String> {
    const PHRASES: [&[u8]; 2] = [b"permission denied", b"access is denied"];
    // Carried between pieces, so a phrase on a boundary is still seen.
    const OVERLAP: usize = 16;
    let mut piece = vec![0u8; 64 * 1024];
    let (mut kept, mut total, mut denied) = (0, 0u64, false);
    loop {
        let read = entry
            .read(&mut piece[kept..])
            .map_err(|e| format!("The collection archive is damaged: {e}"))?;
        if read == 0 {
            return Ok(denied);
        }
        total += read as u64;
        if total > MAX_LOG_BYTES {
            return Err("The collection log is too large".to_string());
        }
        let filled = kept + read;
        piece[kept..filled].make_ascii_lowercase();
        denied |= PHRASES
            .iter()
            .any(|p| piece[..filled].windows(p.len()).any(|w| w == *p));
        kept = filled.min(OVERLAP);
        piece.copy_within(filled - kept..filled, 0);
    }
}

/// Whether `entry` holds rows of `artifact`, or of one of its sources.
fn belongs(entry: &str, artifact: &str) -> bool {
    entry
        .strip_prefix("results/")
        .and_then(|e| e.strip_suffix(".json"))
        .and_then(|e| e.strip_prefix(artifact))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with("%2F"))
}

/// Check every requested artifact; the collector's exit code says nothing.
pub fn inspect<R: Read + Seek>(reader: R, requested: &[&str]) -> Result<Summary, String> {
    let mut zip = open(reader)?;
    let mut rows: Vec<Option<u64>> = vec![None; requested.len()];
    let mut permission_denied = false;
    let mut left = MAX_SCAN_BYTES;
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|e| e.to_string())?;
        let name = entry.name().to_string();
        if name == "log.json" {
            permission_denied = log_reports_denial(entry)?;
        } else if let Some(i) = requested.iter().position(|a| belongs(&name, a)) {
            rows[i] = Some(rows[i].unwrap_or(0) + count_rows(entry, &mut left)?);
        }
    }
    if !requested.is_empty() && rows.iter().all(Option::is_none) {
        return Err("The collector returned no results".to_string());
    }
    let artifacts = requested
        .iter()
        .zip(rows)
        .map(|(name, rows)| ArtifactResult {
            name: name.to_string(),
            rows,
        })
        .collect();
    Ok(Summary {
        artifacts,
        permission_denied,
    })
}

pub fn list<R: Read + Seek>(reader: R) -> Result<Vec<Entry>, String> {
    let mut zip = open(reader)?;
    (0..zip.len())
        .map(|i| {
            let entry = zip.by_index(i).map_err(|e| e.to_string())?;
            Ok(Entry {
                name: entry.name().to_string(),
                size: entry.size(),
            })
        })
        .collect()
}

/// One file as text, whole. Over `max_bytes` is an error, never a cut.
pub fn read<R: Read + Seek>(reader: R, name: &str, max_bytes: u64) -> Result<String, String> {
    let mut zip = open(reader)?;
    let entry = zip
        .by_name(name)
        .map_err(|_| format!("The archive has no file named {name}"))?;
    let mut bytes = Vec::new();
    entry
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("The collection archive is damaged: {e}"))?;
    if bytes.len() as u64 > max_bytes {
        return Err(format!("{name} is too large to read in one piece"));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    fn archive(entries: &[(&str, &str)]) -> Cursor<Vec<u8>> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in entries {
            zip.start_file(*name, zip::write::FileOptions::default())
                .unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap()
    }

    #[test]
    fn says_what_each_requested_artifact_returned() {
        let zip = archive(&[
            ("results/Linux.Sys.Users.json", "{}\n{}\n"),
            ("results/Linux.Sys.Users.json.index", "x"),
            (
                "results/Generic.Client.Info%2FBasicInformation.json",
                "{}\n",
            ),
            ("results/Generic.Client.Info%2FDetailedInfo.json", "{}\n"),
            ("results/Linux.Proc.Arp.json", ""),
            (
                "log.json",
                "{\"message\":\"open /etc/shadow: permission denied\"}\n",
            ),
        ]);
        let summary = inspect(
            zip,
            &[
                "Linux.Sys.Users",
                "Generic.Client.Info",
                "Linux.Proc.Arp",
                "Linux.Sys.Crontab",
            ],
        )
        .unwrap();
        let rows: Vec<_> = summary.artifacts.iter().map(|a| a.rows).collect();
        assert_eq!(rows, [Some(2), Some(2), Some(0), None]);
        assert!(summary.permission_denied);
        assert!(summary.partial());
    }

    #[test]
    fn a_full_collection_is_not_partial() {
        let zip = archive(&[("results/Linux.Sys.Users.json", "{}\n")]);
        let summary = inspect(zip, &["Linux.Sys.Users"]).unwrap();
        assert!(!summary.partial());
    }

    #[test]
    fn an_archive_with_no_results_at_all_is_a_failure() {
        assert!(inspect(archive(&[("log.json", "")]), &["Linux.Sys.Users"]).is_err());
        assert!(inspect(Cursor::new(b"not a zip".to_vec()), &[]).is_err());
    }

    #[test]
    fn lists_files_and_reads_one_whole_or_not_at_all() {
        let zip = archive(&[("results/a.json", "12345"), ("../../etc/passwd", "x")]);
        let listed = list(zip.clone()).unwrap();
        assert_eq!(listed[0].name, "results/a.json");
        assert_eq!(listed[0].size, 5);
        // Names are only ever looked up inside the archive, never used as paths.
        assert_eq!(read(zip.clone(), "../../etc/passwd", 10).unwrap(), "x");
        assert_eq!(read(zip.clone(), "results/a.json", 5).unwrap(), "12345");
        let over = read(zip.clone(), "results/a.json", 4).unwrap_err();
        assert!(over.contains("too large"), "{over}");
        assert!(read(zip, "results/b.json", 9).is_err());
    }

    #[test]
    fn a_huge_log_is_refused_and_phrases_are_found_across_reads() {
        let pad = "x".repeat(64 * 1024 - 8);
        let log = format!("{pad}Permission Denied\n");
        let zip = archive(&[("results/a.json", "{}\n"), ("log.json", &log)]);
        assert!(inspect(zip, &["a"]).unwrap().permission_denied);
        let huge = "x".repeat(MAX_LOG_BYTES as usize + 1);
        let zip = archive(&[("results/a.json", "{}\n"), ("log.json", &huge)]);
        assert!(inspect(zip, &["a"]).is_err());
    }

    #[test]
    fn a_last_row_without_a_newline_counts() {
        let zip = archive(&[("results/a.json", "{}\n{}")]);
        assert_eq!(inspect(zip, &["a"]).unwrap().artifacts[0].rows, Some(2));
    }

    #[test]
    fn a_claimed_file_count_is_checked_before_the_archive_is_parsed() {
        // An end record that claims 60000 files and holds none.
        let mut end = b"PK\x05\x06".to_vec();
        end.extend([0, 0, 0, 0]);
        end.extend(60_000u16.to_le_bytes());
        end.extend(60_000u16.to_le_bytes());
        end.extend([0; 10]);
        let error = list(Cursor::new(end)).unwrap_err();
        assert!(error.contains("too many files"), "{error}");

        // The same claim made through the zip64 records.
        let mut zip64 = b"PK\x06\x06".to_vec();
        zip64.extend(44u64.to_le_bytes());
        zip64.extend([45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        zip64.extend(5_000_000u64.to_le_bytes());
        zip64.extend(5_000_000u64.to_le_bytes());
        zip64.extend([0; 16]);
        zip64.extend(b"PK\x06\x07");
        zip64.extend([0; 4]);
        zip64.extend(0u64.to_le_bytes());
        zip64.extend(1u32.to_le_bytes());
        zip64.extend(b"PK\x05\x06");
        zip64.extend([0; 18]);
        let error = list(Cursor::new(zip64)).unwrap_err();
        assert!(error.contains("too many files"), "{error}");
    }

    #[test]
    fn nothing_may_follow_the_end_record() {
        // The zip reader would look for zip64 records from the end of the file,
        // not from the end record that was checked.
        let mut bytes = archive(&[("results/a.json", "1")]).into_inner();
        bytes.extend(b"PK\x06\x07");
        bytes.extend([0; 38]);
        assert!(list(Cursor::new(bytes)).is_err());
    }

    #[test]
    fn two_files_with_one_name_are_refused() {
        let mut bytes = archive(&[("results/a.json", "1"), ("results/b.json", "2")]).into_inner();
        // Rename b to a in both its headers.
        let at: Vec<usize> = (0..bytes.len() - 14)
            .filter(|&i| &bytes[i..i + 14] == b"results/b.json")
            .collect();
        for i in at {
            bytes[i + 8] = b'a';
        }
        let error = list(Cursor::new(bytes)).unwrap_err();
        assert!(error.contains("same name"), "{error}");
    }
}
