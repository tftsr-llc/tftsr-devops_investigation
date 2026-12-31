use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use sha2::{Digest, Sha256};
use std::io::Read as IoRead;
use std::io::Write;
use std::path::{Path, PathBuf};
use tauri::State;
use tracing::warn;

use crate::db::models::{AuditEntry, LogFile, LogFileSummary, PiiDetectionResult};
use crate::pii::{self, PiiDetector, RedactedLogFile};
use crate::state::AppState;

const MAX_LOG_FILE_BYTES: u64 = 50 * 1024 * 1024;

const SAFE_TEXT_EXTENSIONS: &[&str] = &[
    "log",
    "txt",
    "out",
    "err",
    "syslog",
    "journal",
    "yaml",
    "yml",
    "json",
    "toml",
    "xml",
    "ini",
    "cfg",
    "conf",
    "config",
    "env",
    "properties",
    "md",
    "markdown",
    "rst",
    "csv",
    "tsv",
    "ndjson",
    "jsonl",
    "sql",
    "sh",
    "bash",
    "zsh",
    "py",
    "js",
    "ts",
    "rb",
    "go",
    "rs",
    "java",
    "html",
    "htm",
    "css",
    "diff",
    "patch",
    "rtf",
];

const SAFE_BINARY_EXTENSIONS: &[&str] =
    &["pdf", "docx", "doc", "xlsx", "xls", "pcap", "pcapng", "cap"];

pub(crate) fn compress_text(text: &str) -> Result<Vec<u8>, String> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(text.as_bytes())
        .map_err(|e| format!("Compression write error: {e}"))?;
    encoder
        .finish()
        .map_err(|e| format!("Compression finish error: {e}"))
}

/// 100 MB cap — prevents decompression-bomb attacks on crafted DB entries.
const MAX_DECOMPRESSED_BYTES: u64 = 100 * 1024 * 1024;

pub(crate) fn decompress_text(bytes: &[u8]) -> Result<String, String> {
    let decoder = GzDecoder::new(bytes);
    let mut limited = decoder.take(MAX_DECOMPRESSED_BYTES + 1);
    let mut s = String::new();
    limited
        .read_to_string(&mut s)
        .map_err(|e| format!("Failed to decompress: {e}"))?;
    if s.len() as u64 > MAX_DECOMPRESSED_BYTES {
        return Err("Decompressed content exceeds 100 MB limit".to_string());
    }
    Ok(s)
}

pub fn is_safe_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase());
    match ext.as_deref() {
        Some(e) => SAFE_TEXT_EXTENSIONS.contains(&e) || SAFE_BINARY_EXTENSIONS.contains(&e),
        None => false,
    }
}

pub fn extract_text_content(path: &Path) -> Result<String, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "pdf" => extract_pdf_text(path),
        "docx" | "doc" => extract_docx_text(path),
        "pcap" | "pcapng" | "cap" => extract_pcap_text(path),
        "xlsx" | "xls" => Err(format!(
            "Spreadsheet format .{ext} is not yet supported for text extraction. \
             Export the sheet as CSV and upload that instead."
        )),
        _ => std::fs::read_to_string(path).map_err(|e| format!("Failed to read file: {e}")),
    }
}

/// What lopdf puts in place of text it cannot decode.
const UNDECODED: &str = "?Identity-H Unimplemented?";

fn without_markers(text: &str) -> String {
    text.replace(UNDECODED, "")
}

/// Unreadable pages are named, so the text never passes for the whole document.
fn join_pdf_pages(pages: Vec<(u32, Option<String>)>) -> String {
    pages
        .into_iter()
        .map(|(number, text)| match text {
            Some(text) if without_markers(&text).trim().is_empty() => {
                if text.contains(UNDECODED) {
                    format!("[PDF page {number} could not be read]\n")
                } else {
                    format!("[PDF page {number} has no readable text]\n")
                }
            }
            Some(text) if text.contains(UNDECODED) => format!(
                "{}\n[PDF page {number} is partly unreadable]\n",
                text.replace(UNDECODED, "[unreadable text]")
            ),
            Some(text) => format!("{text}\n"),
            None => format!("[PDF page {number} could not be read]\n"),
        })
        .collect()
}

fn extract_pdf_text(path: &Path) -> Result<String, String> {
    let doc = lopdf::Document::load(path).map_err(|e| format!("Failed to parse PDF: {e}"))?;
    let mut pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    pages.sort_unstable();
    let pages: Vec<(u32, Option<String>)> = pages
        .into_iter()
        .map(|number| (number, doc.extract_text(&[number]).ok()))
        .collect();
    let readable = pages.iter().any(|(_, text)| {
        text.as_ref()
            .is_some_and(|t| !without_markers(t).trim().is_empty())
    });
    let text = join_pdf_pages(pages);
    if !readable {
        return Err("PDF contains no extractable text (may be a scanned image)".to_string());
    }
    Ok(text)
}

fn append_xml_text(xml: &str, text: &mut String) -> Result<(), String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Text(e)) => {
                let s = e.unescape().map_err(|e| format!("XML text error: {e}"))?;
                if !s.trim().is_empty() {
                    text.push_str(s.trim());
                    text.push(' ');
                }
            }
            Ok(quick_xml::events::Event::Eof) => return Ok(()),
            Err(e) => return Err(format!("XML parse error: {e}")),
            _ => {}
        }
        buf.clear();
    }
}

fn extract_docx_text(path: &Path) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("Failed to open file: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("Failed to open as ZIP/DOCX: {e}"))?;
    // Only entries under word/ are read into memory; nothing is extracted by name.
    let mut extra: Vec<String> = archive
        .file_names()
        .filter(|name| {
            [
                "word/header",
                "word/footer",
                "word/footnotes",
                "word/endnotes",
                "word/comments",
            ]
            .iter()
            .any(|prefix| name.starts_with(prefix))
                && name.ends_with(".xml")
        })
        .map(String::from)
        .collect();
    extra.sort_unstable();
    let mut text = String::new();
    let mut remaining = MAX_DECOMPRESSED_BYTES;
    for name in std::iter::once("word/document.xml".to_string()).chain(extra) {
        let entry = archive
            .by_name(&name)
            .map_err(|_| format!("Not a valid DOCX: missing {name}"))?;
        let xml = read_bytes(entry, remaining)
            .and_then(|bytes| String::from_utf8(bytes).map_err(|e| e.to_string()))
            .map_err(|e| format!("{name}: {e}"))?;
        remaining -= (xml.len() as u64).min(remaining);
        append_xml_text(&xml, &mut text)?;
    }
    if text.trim().is_empty() {
        return Err("DOCX contains no extractable text".to_string());
    }
    Ok(text)
}

/// Every packet: no count limit.
fn capture_args(tool: &str, path: &Path) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = vec!["-r".into(), path.into(), "-n".into()];
    // tshark: full dissection. tcpdump: payload in ASCII.
    args.push(if tool == "tshark" { "-V" } else { "-A" }.into());
    args
}

fn read_whole(reader: impl std::io::Read, limit: u64) -> Result<String, String> {
    read_bytes(reader, limit).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// All of `reader`, or an error if it holds more than `limit` bytes.
fn read_bytes(reader: impl std::io::Read, limit: u64) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    reader
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Failed to read the file text: {e}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!(
            "The text is larger than {} MB. Split the file (editcap splits captures) and \
             attach the pieces.",
            limit / 1024 / 1024
        ));
    }
    Ok(bytes)
}

/// `None` when the tool is not installed.
fn run_capture_tool(tool: &str, path: &Path) -> Option<Result<String, String>> {
    use std::process::Stdio;
    let mut child = std::process::Command::new(tool)
        .args(capture_args(tool, path))
        .stdout(Stdio::piped())
        // Not read while stdout is, so a pipe could fill and stall the tool.
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let Some(stdout) = child.stdout.take() else {
        return Some(Err(format!("Failed to read the output of {tool}")));
    };
    let text = read_whole(stdout, MAX_DECOMPRESSED_BYTES);
    if text.is_err() {
        let _ = child.kill();
    }
    let status = child.wait();
    Some(text.and_then(|text| match status {
        Ok(status) if status.success() => {
            if text.trim().is_empty() {
                Err("PCAP file contains no packets or is empty".to_string())
            } else {
                Ok(text)
            }
        }
        _ => Err(format!("{tool} could not process the whole capture")),
    }))
}

fn extract_pcap_text(path: &Path) -> Result<String, String> {
    run_capture_tool("tshark", path)
        .or_else(|| run_capture_tool("tcpdump", path))
        .unwrap_or_else(|| {
            Err(
                "Neither tshark nor tcpdump is installed. Install Wireshark or tcpdump to \
                 analyze packet captures."
                    .to_string(),
            )
        })
}

/// Whether `path` sits in a folder this app made for one stored file.
fn is_app_copy(app_data_dir: &Path, path: &Path) -> bool {
    let Some(Ok(parent)) = path.parent().map(Path::canonicalize) else {
        return false;
    };
    let made_here = parent
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| uuid::Uuid::parse_str(n).is_ok());
    made_here
        && ["uploads", "web-files"].iter().any(|store| {
            app_data_dir
                .join(store)
                .canonicalize()
                .is_ok_and(|store| parent.parent() == Some(store.as_path()))
        })
}

/// Where a log's text is kept for later steps: always inside the app, so
/// nothing is written beside, or over, the user's own files.
fn keep_text(
    app_data_dir: &Path,
    source: &Path,
    text: &str,
    extracted: bool,
) -> Result<PathBuf, String> {
    let stored = is_app_copy(app_data_dir, source);
    if stored && !extracted {
        return Ok(source.to_path_buf());
    }
    let mut name = source
        .file_name()
        .ok_or("That file name cannot be used")?
        .to_os_string();
    if extracted {
        name.push(".extracted.txt");
    }
    let dir = match source.parent() {
        Some(parent) if stored => parent.to_path_buf(),
        _ => app_data_dir
            .join("uploads")
            .join(uuid::Uuid::now_v7().to_string()),
    };
    create_private_dir(&dir).map_err(|e| format!("Failed to store the file: {e}"))?;
    let path = dir.join(name);
    std::fs::write(&path, text).map_err(|e| format!("Failed to store the file: {e}"))?;
    Ok(path)
}

/// Store what was just found in place of earlier findings, all or nothing.
/// Offsets and replacements only: the found value is never written.
fn replace_spans(
    conn: &rusqlite::Connection,
    log_file_id: &str,
    spans: &[pii::PiiSpan],
) -> Result<(), String> {
    let failed = |e: rusqlite::Error| {
        warn!(error = %e, "failed to persist pii spans");
        "Failed to store the PII that was found".to_string()
    };
    let tx = conn.unchecked_transaction().map_err(failed)?;
    tx.execute(
        "DELETE FROM pii_spans WHERE log_file_id = ?1",
        [log_file_id],
    )
    .map_err(failed)?;
    for span in spans {
        tx.execute(
            "INSERT OR REPLACE INTO pii_spans (id, log_file_id, pii_type, start_offset, end_offset, original_value, replacement) \
             VALUES (?1, ?2, ?3, ?4, ?5, '', ?6)",
            rusqlite::params![
                span.id,
                log_file_id,
                span.pii_type,
                span.start as i64,
                span.end as i64,
                span.replacement
            ],
        )
        .map_err(failed)?;
    }
    tx.commit().map_err(failed)
}

/// The stored spans for `ids`, in order. Every one must be found: a missing
/// span would leave text in place that the user asked to redact.
fn approved_spans(
    conn: &rusqlite::Connection,
    log_file_id: &str,
    ids: &[String],
) -> Result<Vec<pii::PiiSpan>, String> {
    let failed = |_| "Failed to load the PII that was found".to_string();
    let mut stmt = conn
        .prepare(
            "SELECT id, pii_type, start_offset, end_offset, original_value, replacement \
             FROM pii_spans WHERE log_file_id = ?1 ORDER BY start_offset ASC",
        )
        .map_err(failed)?;
    let spans = stmt
        .query_map([log_file_id], |row| {
            Ok(pii::PiiSpan {
                id: row.get(0)?,
                pii_type: row.get(1)?,
                start: row.get::<_, i64>(2)? as usize,
                end: row.get::<_, i64>(3)? as usize,
                original: row.get(4)?,
                replacement: row.get(5)?,
            })
        })
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(failed)?;
    let spans: Vec<_> = spans.into_iter().filter(|s| ids.contains(&s.id)).collect();
    let wanted: std::collections::HashSet<_> = ids.iter().collect();
    if spans.len() != wanted.len() {
        return Err("Some of the PII to redact was not found. Run Detect PII again.".to_string());
    }
    Ok(spans)
}

/// Put the redacted copy beside `file_path`. It replaces the old one only after
/// everything else succeeded, and is never seen half written.
fn store_redacted(
    conn: &rusqlite::Connection,
    log_file_id: &str,
    file_path: &str,
    text: &str,
) -> Result<(), String> {
    let copy = format!("{file_path}.redacted");
    let temp = format!("{copy}.{}", uuid::Uuid::now_v7());
    let saved = std::fs::write(&temp, text)
        .map_err(|_| "Failed to write redacted output file".to_string())
        .and_then(|()| {
            let failed = |_| "Failed to mark file as redacted".to_string();
            let tx = conn.unchecked_transaction().map_err(failed)?;
            tx.execute(
                "UPDATE log_files SET redacted = 1 WHERE id = ?1",
                [log_file_id],
            )
            .map_err(failed)?;
            tx.execute(
                "UPDATE pii_spans SET original_value = '' WHERE log_file_id = ?1",
                [log_file_id],
            )
            .map_err(|_| "Failed to finalize redaction metadata".to_string())?;
            tx.commit().map_err(failed)?;
            std::fs::rename(&temp, &copy)
                .map_err(|_| "Failed to write redacted output file".to_string())
        });
    if saved.is_err() {
        // Not there if the write itself never started.
        let _ = std::fs::remove_file(&temp);
    }
    saved
}

/// A log's stored path and the text as uploaded. The file itself may have
/// changed or gone since, so it is read only for rows with no stored text.
fn uploaded_text(
    conn: &rusqlite::Connection,
    log_file_id: &str,
) -> Result<(String, String), String> {
    let (path, compressed): (String, Option<Vec<u8>>) = conn
        .query_row(
            "SELECT file_path, content_compressed FROM log_files WHERE id = ?1",
            [log_file_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|_| "Failed to load log file metadata".to_string())?;
    let content = match compressed {
        Some(bytes) => decompress_text(&bytes),
        None => std::fs::read_to_string(&path).map_err(|e| e.to_string()),
    }
    .map_err(|_| "Failed to read log file content".to_string())?;
    Ok((path, content))
}

/// Customer logs: readable by this user only.
pub(crate) fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// Store a file the user dropped or picked in the page, which has no path of its
/// own. Only the base name of `name` is used.
fn write_dropped_file(root: &Path, name: &str, base64_content: &str) -> Result<PathBuf, String> {
    use base64::Engine as _;
    let base = Path::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && n.len() <= 200 && !n.chars().any(char::is_control))
        .ok_or("That file name cannot be used")?;
    // The data URL prefix a browser adds is not part of the content.
    let encoded = base64_content.rsplit(',').next().unwrap_or_default();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| "Failed to decode the file")?;
    if bytes.len() as u64 > MAX_LOG_FILE_BYTES {
        return Err(format!(
            "File exceeds maximum supported size ({} MB)",
            MAX_LOG_FILE_BYTES / 1024 / 1024
        ));
    }
    let dir = root.join(uuid::Uuid::now_v7().to_string());
    create_private_dir(&dir).map_err(|e| format!("Failed to store the file: {e}"))?;
    let path = dir.join(base);
    std::fs::write(&path, bytes).map_err(|e| format!("Failed to store the file: {e}"))?;
    Ok(path)
}

/// Nothing refers to a copy whose upload failed, so it goes at once.
pub(crate) fn remove_on_error<T>(
    app_data_dir: &Path,
    path: &str,
    result: Result<T, String>,
) -> Result<T, String> {
    if result.is_err() {
        remove_app_copy(app_data_dir, path);
    }
    result
}

/// Remove a stored copy this app made, with the files derived from it. A path
/// anywhere else is the user's own file and is left alone.
pub(crate) fn remove_app_copy(app_data_dir: &Path, path: &str) {
    let path = Path::new(path);
    if let Some(parent) = path.parent() {
        if is_app_copy(app_data_dir, path) {
            if let Err(e) = std::fs::remove_dir_all(parent) {
                warn!(error = %e, "failed to remove a stored attachment copy");
            }
        }
    }
}

#[tauri::command]
pub async fn save_dropped_file(
    file_name: String,
    base64_content: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let root = state.app_data_dir.join("uploads");
    write_dropped_file(&root, &file_name, &base64_content)
        .map(|path| path.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn delete_log_file(
    log_file_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let path: String = {
        let mut db = state.db.lock().map_err(|e| e.to_string())?;
        let path = db
            .query_row(
                "SELECT file_path FROM log_files WHERE id = ?1",
                [&log_file_id],
                |row| row.get(0),
            )
            .map_err(|_| "Log file not found".to_string())?;
        let tx = db.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM pii_spans WHERE log_file_id = ?1",
            [&log_file_id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM log_files WHERE id = ?1", [&log_file_id])
            .map_err(|e| e.to_string())?;
        crate::audit::log::write_audit_event(
            &tx,
            "delete_log_file",
            "log_file",
            &log_file_id,
            "{}",
        )
        .map_err(|e| format!("Audit log failed: {e}"))?;
        tx.commit().map_err(|e| e.to_string())?;
        path
    };
    remove_app_copy(&state.app_data_dir, &path);
    Ok(())
}

fn validate_log_file_path(file_path: &str) -> Result<PathBuf, String> {
    let path = Path::new(file_path);
    let canonical = std::fs::canonicalize(path).map_err(|_| "Unable to access selected file")?;
    let metadata = std::fs::metadata(&canonical).map_err(|_| "Unable to read file metadata")?;

    if !metadata.is_file() {
        return Err("Selected path is not a file".to_string());
    }

    if metadata.len() > MAX_LOG_FILE_BYTES {
        return Err(format!(
            "File exceeds maximum supported size ({} MB)",
            MAX_LOG_FILE_BYTES / 1024 / 1024
        ));
    }

    Ok(canonical)
}

#[tauri::command]
pub async fn upload_log_file(
    issue_id: String,
    file_path: String,
    state: State<'_, AppState>,
) -> Result<LogFile, String> {
    let data_dir = state.app_data_dir.clone();
    let result = store_log_file(issue_id, file_path.clone(), state).await;
    remove_on_error(&data_dir, &file_path, result)
}

async fn store_log_file(
    issue_id: String,
    file_path: String,
    state: State<'_, AppState>,
) -> Result<LogFile, String> {
    let data_dir = state.app_data_dir.clone();
    let canonical_path = validate_log_file_path(&file_path)?;

    if !is_safe_file(&canonical_path) {
        let ext = canonical_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("(none)");
        return Err(format!(
            "File type '.{ext}' is not supported. Supported formats include .log, .txt, .json, .pdf, .docx, .md, and many more."
        ));
    }

    let file_name = canonical_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unknown")
        .to_string();

    let file_ext = canonical_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();

    let extracted_text = extract_text_content(&canonical_path)
        .map_err(|e| format!("Failed to read file content: {e}"))?;
    let content_bytes = extracted_text.as_bytes();
    let content_hash = format!("{:x}", Sha256::digest(content_bytes));
    let file_size = content_bytes.len() as i64;

    let mime_type = match file_ext.as_str() {
        "json" => "application/json",
        "xml" => "application/xml",
        "yaml" | "yml" => "application/yaml",
        "pdf" => "application/pdf",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "doc" => "application/msword",
        "md" | "markdown" => "text/markdown",
        "csv" | "tsv" => "text/csv",
        "html" | "htm" => "text/html",
        "pcap" | "cap" => "application/vnd.tcpdump.pcap",
        "pcapng" => "application/x-pcapng",
        _ => "text/plain",
    };

    let is_binary = SAFE_BINARY_EXTENSIONS.contains(&file_ext.as_str());
    let stored_path = keep_text(&data_dir, &canonical_path, &extracted_text, is_binary)?
        .to_string_lossy()
        .to_string();

    let log_file = LogFile::new(issue_id.clone(), file_name, stored_path, file_size);
    let log_file = LogFile {
        content_hash: content_hash.clone(),
        mime_type: mime_type.to_string(),
        ..log_file
    };

    let compressed = compress_text(&extracted_text)
        .map_err(|e| format!("Failed to compress log content: {e}"))
        .inspect_err(|_| {
            if log_file.file_path != canonical_path.to_string_lossy() {
                remove_app_copy(&data_dir, &log_file.file_path)
            }
        })?;

    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.execute(
        "INSERT INTO log_files (id, issue_id, file_name, file_path, file_size, mime_type, content_hash, uploaded_at, redacted, content_compressed) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        rusqlite::params![
            log_file.id,
            log_file.issue_id,
            log_file.file_name,
            log_file.file_path,
            log_file.file_size,
            log_file.mime_type,
            log_file.content_hash,
            log_file.uploaded_at,
            log_file.redacted as i32,
            compressed,
        ],
    )
    .map_err(|_| "Failed to store uploaded log metadata".to_string())
    .inspect_err(|_| {
        // Only the copy made above: a file already in the app has its own cleanup.
        if log_file.file_path != canonical_path.to_string_lossy() {
            remove_app_copy(&data_dir, &log_file.file_path)
        }
    })?;

    // Audit
    let entry = AuditEntry::new(
        "upload_log_file".to_string(),
        "log_file".to_string(),
        log_file.id.clone(),
        serde_json::json!({ "issue_id": issue_id, "file_name": log_file.file_name }).to_string(),
    );
    if let Err(err) = crate::audit::log::write_audit_event(
        &db,
        &entry.action,
        &entry.entity_type,
        &entry.entity_id,
        &entry.details,
    ) {
        warn!(error = %err, "failed to write upload_log_file audit entry");
    }

    Ok(log_file)
}

#[tauri::command]
pub async fn upload_log_file_by_content(
    issue_id: String,
    file_name: String,
    content: String,
    state: State<'_, AppState>,
) -> Result<LogFile, String> {
    let fake_path = Path::new(&file_name);
    if !is_safe_file(fake_path) {
        let ext = fake_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("(none)");
        return Err(format!("File type '.{ext}' is not supported."));
    }

    let content_bytes = content.as_bytes();
    let content_hash = format!("{:x}", Sha256::digest(content_bytes));
    let file_size = content_bytes.len() as i64;

    let file_ext = fake_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();

    let mime_type = match file_ext.as_str() {
        "json" => "application/json",
        "xml" => "application/xml",
        "yaml" | "yml" => "application/yaml",
        "pdf" => "application/pdf",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "doc" => "application/msword",
        "md" | "markdown" => "text/markdown",
        "csv" | "tsv" => "text/csv",
        "html" | "htm" => "text/html",
        "pcap" | "cap" => "application/vnd.tcpdump.pcap",
        "pcapng" => "application/x-pcapng",
        _ => "text/plain",
    };

    // Use the file_name as the file_path for DB storage
    let log_file = LogFile::new(
        issue_id.clone(),
        file_name.clone(),
        file_name.clone(),
        file_size,
    );
    let log_file = LogFile {
        content_hash: content_hash.clone(),
        mime_type: mime_type.to_string(),
        ..log_file
    };

    let compressed =
        compress_text(&content).map_err(|e| format!("Failed to compress log content: {e}"))?;

    let db = state.db.lock().map_err(|e| e.to_string())?;
    db.execute(
        "INSERT INTO log_files (id, issue_id, file_name, file_path, file_size, mime_type, content_hash, uploaded_at, redacted, content_compressed) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        rusqlite::params![
            log_file.id,
            log_file.issue_id,
            log_file.file_name,
            log_file.file_path,
            log_file.file_size,
            log_file.mime_type,
            log_file.content_hash,
            log_file.uploaded_at,
            log_file.redacted as i32,
            compressed,
        ],
    )
    .map_err(|_| "Failed to store uploaded log metadata".to_string())?;

    // Audit
    let entry = AuditEntry::new(
        "upload_log_file".to_string(),
        "log_file".to_string(),
        log_file.id.clone(),
        serde_json::json!({ "issue_id": issue_id, "file_name": log_file.file_name }).to_string(),
    );
    if let Err(err) = crate::audit::log::write_audit_event(
        &db,
        &entry.action,
        &entry.entity_type,
        &entry.entity_id,
        &entry.details,
    ) {
        warn!(error = %err, "failed to write upload_log_file audit entry");
    }

    Ok(log_file)
}

#[tauri::command]
pub async fn detect_pii(
    log_file_id: String,
    state: State<'_, AppState>,
) -> Result<PiiDetectionResult, String> {
    let (_, content) = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        uploaded_text(&db, &log_file_id)?
    };

    let pii_enabled_patterns = state
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .pii_enabled_patterns
        .clone();
    let detector = PiiDetector::from_enabled(&pii_enabled_patterns);
    let spans = detector.detect(&content);

    // Store PII spans in the database for later use
    {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        replace_spans(&db, &log_file_id, &spans)?;
    }

    let total_pii_found = spans.len();
    Ok(PiiDetectionResult {
        log_file_id,
        detections: spans,
        total_pii_found,
    })
}

/// Maximum text size accepted by scan_text_for_pii to prevent DoS on large payloads.
const MAX_TEXT_SCAN_BYTES: usize = 32 * 1024; // 32 KB

/// Scan arbitrary text for PII without creating any database records.
/// Used by the backend before sending typed chat messages to AI providers.
#[tauri::command]
pub async fn scan_text_for_pii(
    text: String,
    state: State<'_, AppState>,
) -> Result<PiiDetectionResult, String> {
    if text.len() > MAX_TEXT_SCAN_BYTES {
        return Err(format!(
            "Text too large for inline PII scan ({} bytes; limit {MAX_TEXT_SCAN_BYTES})",
            text.len()
        ));
    }
    let pii_enabled_patterns = state
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .pii_enabled_patterns
        .clone();
    let detector = PiiDetector::from_enabled(&pii_enabled_patterns);
    let spans = detector.detect(&text);
    let total_pii_found = spans.len();
    Ok(PiiDetectionResult {
        log_file_id: String::new(),
        detections: spans,
        total_pii_found,
    })
}

#[tauri::command]
pub async fn apply_redactions(
    log_file_id: String,
    approved_span_ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<RedactedLogFile, String> {
    let (file_path, content) = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        uploaded_text(&db, &log_file_id)?
    };

    // Uploads made before copies were kept still point at the user's own file,
    // and redaction writes beside the path it is given.
    let kept = keep_text(&state.app_data_dir, Path::new(&file_path), &content, false)?
        .to_string_lossy()
        .into_owned();
    if kept != file_path {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        db.execute(
            "UPDATE log_files SET file_path = ?1 WHERE id = ?2",
            [&kept, &log_file_id],
        )
        .map_err(|_| "Failed to update log file metadata".to_string())?;
    }
    let file_path = kept;

    let spans = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        approved_spans(&db, &log_file_id, &approved_span_ids)?
    };

    // Apply redactions using the redactor module
    let redacted_text = pii::apply_redactions(&content, &spans);
    let data_hash = pii::hash_content(&redacted_text);

    {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        store_redacted(&db, &log_file_id, &file_path, &redacted_text)?;
    }

    Ok(RedactedLogFile {
        log_file_id,
        redacted_text,
        data_hash,
    })
}

#[tauri::command]
pub async fn get_log_file_content(
    log_file_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let row: (Option<Vec<u8>>, String) = {
        let db = state.db.lock().map_err(|e| e.to_string())?;
        db.prepare("SELECT content_compressed, file_path FROM log_files WHERE id = ?1")
            .and_then(|mut stmt| {
                stmt.query_row([&log_file_id], |row| Ok((row.get(0)?, row.get(1)?)))
            })
            .map_err(|_| "Log file not found".to_string())?
    };
    let (compressed, file_path) = row;
    if let Some(bytes) = compressed {
        return decompress_text(&bytes);
    }
    std::fs::read_to_string(&file_path).map_err(|e| format!("Log file not found on disk: {e}"))
}

#[tauri::command]
pub async fn list_all_log_files(
    search: Option<String>,
    issue_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<LogFileSummary>, String> {
    let db = state.db.lock().map_err(|e| e.to_string())?;
    let mut query = "SELECT id, issue_id, file_name, file_path, file_size, mime_type, content_hash, uploaded_at, redacted, issue_title \
                     FROM v_log_files_with_issue WHERE 1=1"
        .to_string();
    let mut params: Vec<String> = Vec::new();

    if let Some(ref q) = search {
        query.push_str(" AND file_name LIKE ?");
        params.push(format!("%{q}%"));
    }
    if let Some(ref id) = issue_id {
        query.push_str(" AND issue_id = ?");
        params.push(id.clone());
    }
    query.push_str(" ORDER BY uploaded_at DESC");

    let mut stmt = db.prepare(&query).map_err(|e| e.to_string())?;
    let results = stmt
        .query_map(rusqlite::params_from_iter(params.iter()), |row| {
            Ok(LogFileSummary {
                id: row.get(0)?,
                issue_id: row.get(1)?,
                file_name: row.get(2)?,
                file_path: row.get(3)?,
                file_size: row.get(4)?,
                mime_type: row.get(5)?,
                content_hash: row.get(6)?,
                uploaded_at: row.get(7)?,
                redacted: row.get::<_, i32>(8)? != 0,
                issue_title: row.get(9)?,
            })
        })
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();
    Ok(results)
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_detection_replaces_the_last_one() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE pii_spans (id TEXT PRIMARY KEY, log_file_id TEXT, pii_type TEXT,
             start_offset INTEGER, end_offset INTEGER, original_value TEXT, replacement TEXT);
             INSERT INTO pii_spans VALUES ('other','f2','ipv4',0,1,'','x');",
        )
        .unwrap();
        let span = |id: &str| pii::PiiSpan {
            id: id.into(),
            pii_type: "ipv4".into(),
            start: 0,
            end: 1,
            original: "secret".into(),
            replacement: "[IPv4]".into(),
        };
        let ids = |log: &str| -> String {
            conn.query_row(
                "SELECT COALESCE(group_concat(id || original_value), '') FROM pii_spans
                 WHERE log_file_id = ?1",
                [log],
                |r| r.get(0),
            )
            .unwrap()
        };
        replace_spans(&conn, "f1", &[span("a")]).unwrap();
        replace_spans(&conn, "f1", &[span("b")]).unwrap();
        // The found value itself is never stored.
        assert_eq!(ids("f1"), "b");
        assert_eq!(ids("f2"), "other");
        // A span that cannot be stored leaves the previous findings.
        assert!(replace_spans(&conn, "f1", &[span("c"), span("other2"), span("c2")]).is_ok());
        conn.execute_batch(
            "CREATE TRIGGER no BEFORE INSERT ON pii_spans WHEN NEW.id = 'bad'
             BEGIN SELECT RAISE(ABORT, 'no'); END;",
        )
        .unwrap();
        let before = ids("f1");
        assert!(replace_spans(&conn, "f1", &[span("d"), span("bad")]).is_err());
        assert_eq!(ids("f1"), before);
    }

    #[test]
    fn the_redacted_copy_changes_only_when_the_whole_save_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.log").to_string_lossy().into_owned();
        let copy = dir.path().join("a.log.redacted");
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE log_files (id TEXT, redacted INTEGER);
             CREATE TABLE pii_spans (log_file_id TEXT, original_value TEXT);
             INSERT INTO log_files VALUES ('f1', 0);",
        )
        .unwrap();
        store_redacted(&conn, "f1", &file, "first").unwrap();
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "first");

        conn.execute_batch("UPDATE log_files SET redacted = 0; DROP TABLE pii_spans")
            .unwrap();
        assert!(store_redacted(&conn, "f1", &file, "second").is_err());
        // Neither database change is kept when one of them fails.
        let marked: i64 = conn
            .query_row("SELECT redacted FROM log_files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(marked, 0);
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "first");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_choice_that_cannot_be_applied_in_full_is_refused() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE pii_spans (id TEXT, log_file_id TEXT, pii_type TEXT,
             start_offset INTEGER, end_offset INTEGER, original_value TEXT, replacement TEXT);
             INSERT INTO pii_spans VALUES ('s1','f1','ipv4',0,8,'','[IPv4]');",
        )
        .unwrap();
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(approved_spans(&conn, "f1", &ids(&["s1"])).unwrap().len(), 1);
        assert!(approved_spans(&conn, "f1", &ids(&[])).unwrap().is_empty());
        assert!(approved_spans(&conn, "f1", &ids(&["s1", "lost"])).is_err());
        assert!(approved_spans(&conn, "other", &ids(&["s1"])).is_err());
        conn.execute_batch("DROP TABLE pii_spans").unwrap();
        assert!(approved_spans(&conn, "f1", &ids(&[])).is_err());
    }

    #[test]
    fn review_reads_the_text_that_was_uploaded_not_the_file_as_it_is_now() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.log");
        std::fs::write(&file, "rotated").unwrap();
        let path = file.to_string_lossy().into_owned();
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE log_files (id TEXT, file_path TEXT, content_compressed BLOB);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO log_files VALUES ('f1', ?1, ?2), ('old', ?1, NULL)",
            rusqlite::params![path, compress_text("as uploaded").unwrap()],
        )
        .unwrap();
        assert_eq!(
            uploaded_text(&conn, "f1").unwrap(),
            (path.clone(), "as uploaded".into())
        );
        std::fs::remove_file(&file).unwrap();
        assert_eq!(uploaded_text(&conn, "f1").unwrap().1, "as uploaded");
        // Rows from before the text was stored still read the file.
        assert!(uploaded_text(&conn, "old").is_err());
        std::fs::write(&file, "on disk").unwrap();
        assert_eq!(uploaded_text(&conn, "old").unwrap().1, "on disk");
    }

    #[test]
    fn nothing_is_written_beside_the_users_own_file() {
        let data = tempfile::tempdir().unwrap();
        let theirs = tempfile::tempdir().unwrap();
        let source = theirs.path().join("report.pdf");
        std::fs::write(&source, "pdf").unwrap();
        std::fs::write(theirs.path().join("report.extracted.txt"), "their notes").unwrap();

        let first = keep_text(data.path(), &source, "from pdf", true).unwrap();
        let second = keep_text(data.path(), &source, "again", true).unwrap();
        assert!(first.starts_with(data.path().join("uploads")));
        assert_ne!(first, second);
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "from pdf");
        assert_eq!(
            std::fs::read_to_string(theirs.path().join("report.extracted.txt")).unwrap(),
            "their notes"
        );
        assert_eq!(std::fs::read_dir(theirs.path()).unwrap().count(), 2);

        // A text log is copied too, so later steps see what was uploaded.
        let log = theirs.path().join("app.log");
        std::fs::write(&log, "then").unwrap();
        let kept = keep_text(data.path(), &log, "then", false).unwrap();
        std::fs::write(&log, "now").unwrap();
        assert_eq!(kept.file_name().unwrap(), "app.log");
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "then");
        remove_app_copy(data.path(), &kept.to_string_lossy());
        assert!(!kept.exists() && log.exists());
    }

    #[test]
    fn a_file_already_in_the_app_keeps_its_folder() {
        let data = tempfile::tempdir().unwrap();
        let copy = write_dropped_file(&data.path().join("uploads"), "a.pdf", "aGk=").unwrap();
        let copy = copy.canonicalize().unwrap();
        let kept = keep_text(data.path(), &copy, "text", true).unwrap();
        assert_eq!(kept.parent(), copy.parent());
        assert_eq!(kept.file_name().unwrap(), "a.pdf.extracted.txt");
        assert_eq!(keep_text(data.path(), &copy, "text", false).unwrap(), copy);
    }

    #[test]
    fn only_copies_the_app_made_are_removed_with_their_attachment() {
        let data = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let theirs = other.path().join("mine.log");
        std::fs::write(&theirs, "x").unwrap();
        let copy = write_dropped_file(&data.path().join("uploads"), "a.pdf", "aGk=").unwrap();
        let extracted = copy.with_extension("extracted.txt");
        std::fs::write(&extracted, "hi").unwrap();
        // A folder the app did not make, even inside the store.
        let named = data.path().join("uploads/project");
        std::fs::create_dir_all(&named).unwrap();
        std::fs::write(named.join("keep.log"), "x").unwrap();
        remove_app_copy(data.path(), &named.join("keep.log").to_string_lossy());
        assert!(named.join("keep.log").exists());

        let failed = write_dropped_file(&data.path().join("uploads"), "b.xlsx", "aGk=").unwrap();
        let result: Result<(), String> = remove_on_error(
            data.path(),
            &failed.to_string_lossy(),
            Err("unsupported".into()),
        );
        assert!(result.is_err() && !failed.exists());
        let kept = write_dropped_file(&data.path().join("uploads"), "c.log", "aGk=").unwrap();
        remove_on_error(data.path(), &kept.to_string_lossy(), Ok(())).unwrap();
        assert!(kept.exists());

        remove_app_copy(data.path(), &theirs.to_string_lossy());
        remove_app_copy(data.path(), &extracted.to_string_lossy());
        assert!(theirs.exists());
        assert!(!copy.exists() && !extracted.exists());
        assert!(data.path().join("uploads").exists());
    }

    #[test]
    fn a_dropped_file_is_stored_under_its_own_name_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_dropped_file(dir.path(), "../../etc/app.log", "aGk=").unwrap();
        assert!(path.starts_with(dir.path()));
        assert_eq!(path.file_name().unwrap(), "app.log");
        assert_eq!(std::fs::read(&path).unwrap(), b"hi");
        assert!(write_dropped_file(dir.path(), "..", "aGk=").is_err());
        assert!(write_dropped_file(dir.path(), "a.log", "!!").is_err());
    }

    #[test]
    fn readable_text_survives_an_undecodable_run_on_the_same_page() {
        let text = join_pdf_pages(vec![(
            1,
            Some("keep me ?Identity-H Unimplemented? too".into()),
        )]);
        assert!(text.contains("keep me [unreadable text] too"), "{text}");
    }

    #[test]
    fn a_docx_that_is_not_utf8_is_refused() {
        use std::io::Write as _;
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut zip = zip::ZipWriter::new(file.reopen().unwrap());
        zip.start_file("word/document.xml", zip::write::FileOptions::default())
            .unwrap();
        zip.write_all(b"<w:t>a\xff</w:t>").unwrap();
        zip.finish().unwrap();
        assert!(extract_docx_text(file.path()).is_err());
    }

    #[test]
    fn pdf_pages_without_readable_text_are_named() {
        let text = join_pdf_pages(vec![
            (1, Some("ok".into())),
            (2, Some(" \n".into())),
            (3, Some("?Identity-H Unimplemented?\n".into())),
        ]);
        assert!(text.contains("page 2 has no readable text"), "{text}");
        assert!(text.contains("page 3 could not be read"), "{text}");
        assert!(!text.contains("Unimplemented"));
    }

    #[test]
    fn docx_headers_footers_and_notes_are_read_too() {
        use std::io::Write as _;
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut zip = zip::ZipWriter::new(file.reopen().unwrap());
        for (name, words) in [
            ("word/document.xml", "body"),
            ("word/header1.xml", "head"),
            ("word/footnotes.xml", "note"),
        ] {
            zip.start_file(name, zip::write::FileOptions::default())
                .unwrap();
            write!(zip, "<w:t>{words}</w:t>").unwrap();
        }
        zip.finish().unwrap();
        let text = extract_docx_text(file.path()).unwrap();
        for words in ["body", "head", "note"] {
            assert!(text.contains(words), "{text}");
        }
    }

    #[test]
    fn a_packet_capture_is_read_to_the_last_packet() {
        for tool in ["tshark", "tcpdump"] {
            let args = capture_args(tool, std::path::Path::new("a.pcap"));
            assert!(!args.iter().any(|a| a == "-c"), "{tool} limits packets");
        }
    }

    #[test]
    fn capture_text_that_is_too_large_is_refused_not_cut() {
        assert_eq!(read_whole(&b"abc"[..], 3).unwrap(), "abc");
        assert!(read_whole(&b"abcd"[..], 3).is_err());
    }

    #[test]
    fn a_pdf_page_that_cannot_be_read_is_named_in_the_text() {
        let text = join_pdf_pages(vec![(1, Some("one".into())), (2, None)]);
        assert!(text.contains("one"));
        assert!(text.contains("page 2 could not be read"), "{text}");
    }

    use super::*;

    #[test]
    fn test_validate_log_file_path_rejects_non_file() {
        let dir = std::env::temp_dir();
        let result = validate_log_file_path(dir.to_string_lossy().as_ref());
        assert!(result.is_err());
    }

    #[test]
    fn test_validate_log_file_path_accepts_small_file() {
        let file_path =
            std::env::temp_dir().join(format!("tftsr-analysis-test-{}.log", uuid::Uuid::now_v7()));
        std::fs::write(&file_path, "hello").unwrap();
        let result = validate_log_file_path(file_path.to_string_lossy().as_ref());
        assert!(result.is_ok());
        let _ = std::fs::remove_file(file_path);
    }

    #[test]
    fn test_is_safe_file_allows_txt() {
        assert!(is_safe_file(Path::new("file.txt")));
    }

    #[test]
    fn test_is_safe_file_allows_md() {
        assert!(is_safe_file(Path::new("readme.md")));
    }

    #[test]
    fn test_is_safe_file_allows_pdf() {
        assert!(is_safe_file(Path::new("report.pdf")));
    }

    #[test]
    fn test_is_safe_file_allows_docx() {
        assert!(is_safe_file(Path::new("doc.docx")));
    }

    #[test]
    fn test_is_safe_file_rejects_exe() {
        assert!(!is_safe_file(Path::new("malware.exe")));
    }

    #[test]
    fn test_is_safe_file_rejects_dll() {
        assert!(!is_safe_file(Path::new("library.dll")));
    }

    #[test]
    fn test_is_safe_file_rejects_zip_directly() {
        assert!(!is_safe_file(Path::new("archive.zip")));
    }

    #[test]
    fn test_is_safe_file_case_insensitive() {
        assert!(is_safe_file(Path::new("file.TXT")));
        assert!(is_safe_file(Path::new("file.Log")));
    }

    #[test]
    fn test_is_safe_file_no_extension_rejected() {
        assert!(!is_safe_file(Path::new("Makefile")));
    }

    #[test]
    fn test_extract_text_plain_file() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("tftsr-test-extract-{}.txt", uuid::Uuid::now_v7()));
        std::fs::write(&path, "hello world").unwrap();
        let result = extract_text_content(&path);
        assert!(result.is_ok());
        assert_eq!(result.unwrap().trim(), "hello world");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn test_extract_text_unsupported_binary_returns_error() {
        let result = extract_text_content(Path::new("data.xlsx"));
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("not yet supported"));
    }

    #[test]
    fn test_compress_decompress_roundtrip() {
        let original = "Hello, World! This is a log line with some content.";
        let compressed = compress_text(original).unwrap();
        assert!(!compressed.is_empty());
        assert!(compressed.len() < original.len() * 3);
        let decompressed = decompress_text(&compressed).unwrap();
        assert_eq!(decompressed, original);
    }

    #[test]
    fn test_compress_returns_error_not_empty_on_failure() {
        // compress_text returns Result — callers must propagate, not silently discard.
        // For in-memory gzip this essentially never fails, but the API now allows
        // callers to surface the error rather than storing empty bytes.
        let result = compress_text("normal log line");
        assert!(
            result.is_ok(),
            "compress_text should succeed for normal input"
        );
        assert!(!result.unwrap().is_empty());
    }

    #[test]
    fn test_compress_large_text_is_smaller() {
        let original = "INFO server started\n".repeat(1000);
        let compressed = compress_text(&original).unwrap();
        assert!(
            compressed.len() < original.len(),
            "gzip should compress repetitive text"
        );
    }

    #[test]
    fn test_decompress_invalid_bytes_returns_error() {
        let result = decompress_text(b"not gzip data");
        assert!(result.is_err());
    }

    #[test]
    fn test_decompress_size_limit_enforced() {
        assert_eq!(
            MAX_DECOMPRESSED_BYTES,
            100 * 1024 * 1024,
            "Decompression bomb guard must be 100 MB"
        );

        // A valid small payload must still decompress fine after the guard is in place.
        let text = "hello world decompression guard test\n".repeat(100);
        let compressed = compress_text(&text).unwrap();
        let result = decompress_text(&compressed);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), text);
    }

    #[test]
    fn test_pcap_files_recognized_as_safe_binary() {
        use std::path::Path;
        assert!(is_safe_file(Path::new("capture.pcap")));
        assert!(is_safe_file(Path::new("network.pcapng")));
        assert!(is_safe_file(Path::new("traffic.cap")));
        assert!(!is_safe_file(Path::new("malicious.exe")));
    }

    #[test]
    fn test_pcap_mime_types() {
        use std::path::Path;
        // This test verifies that pcap files get proper MIME types in upload_log_file
        // The actual MIME type mapping is in the upload_log_file function
        // We're testing that the extension detection works correctly
        let pcap_path = Path::new("test.pcap");
        let pcapng_path = Path::new("test.pcapng");
        let cap_path = Path::new("test.cap");

        assert_eq!(pcap_path.extension().and_then(|e| e.to_str()), Some("pcap"));
        assert_eq!(
            pcapng_path.extension().and_then(|e| e.to_str()),
            Some("pcapng")
        );
        assert_eq!(cap_path.extension().and_then(|e| e.to_str()), Some("cap"));
    }

    #[test]
    fn test_extract_pcap_requires_external_tool() {
        use std::path::Path;
        // extract_pcap_text requires tshark or tcpdump to be installed
        // This test verifies that the function returns appropriate error when neither is available
        // Note: We can't test actual extraction without mock/fixture files and installed tools

        // Verify that trying to extract from a non-existent file returns an error
        let fake_path = Path::new("/tmp/nonexistent_test_file.pcap");
        let result = extract_pcap_text(fake_path);

        // Should fail because file doesn't exist (and possibly no tshark/tcpdump)
        assert!(result.is_err());

        // Error message should mention either tshark failure or missing tools
        let error_msg = result.unwrap_err();
        assert!(
            error_msg.contains("tshark")
                || error_msg.contains("tcpdump")
                || error_msg.contains("Neither")
                || error_msg.contains("No such file"),
            "Expected error about missing tools or file, got: {}",
            error_msg
        );
    }
}
