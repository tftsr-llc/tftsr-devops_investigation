use tauri::State;
use tracing::warn;

use crate::db::models::AuditEntry;
use crate::docs::evidence::{load_command_evidence, CommandEvidence};
use crate::docs::{
    exporter, generate_postmortem_markdown_with_evidence, generate_rca_markdown_with_evidence,
};
use crate::state::AppState;

use serde::{Deserialize, Serialize};

/// Document record returned to the frontend.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    pub id: String,
    pub issue_id: String,
    pub doc_type: String,
    pub title: String,
    pub content_md: String,
    pub created_at: String,
    pub updated_at: String,
}

fn load_evidence(
    state: &State<'_, AppState>,
    issue_id: &str,
) -> Result<Vec<CommandEvidence>, String> {
    let patterns = state
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .pii_enabled_patterns
        .clone();
    let db = state.db.lock().map_err(|e| e.to_string())?;
    load_command_evidence(&db, issue_id, &patterns)
}

#[tauri::command]
pub async fn generate_rca(
    issue_id: String,
    state: State<'_, AppState>,
) -> Result<Document, String> {
    let issue_detail = super::db::get_issue(issue_id.clone(), state.clone()).await?;

    let evidence = load_evidence(&state, &issue_id)?;
    let content_md = generate_rca_markdown_with_evidence(&issue_detail, &evidence);

    let doc_id = uuid::Uuid::now_v7().to_string();
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();

    let document = Document {
        id: doc_id.clone(),
        issue_id: issue_id.clone(),
        doc_type: "rca".to_string(),
        title: format!("RCA: {title}", title = issue_detail.issue.title),
        content_md: content_md.clone(),
        created_at: now.clone(),
        updated_at: now,
    };

    // Audit - capture document metadata
    let db = state.db.lock().map_err(|e| e.to_string())?;
    let audit_details = serde_json::json!({
        "issue_id": issue_id,
        "issue_title": issue_detail.issue.title,
        "doc_type": "rca",
        "doc_title": document.title,
        "content_length": content_md.len(),
        "content_preview": audit_preview(&content_md),
    });
    let entry = AuditEntry::new(
        "generate_rca".to_string(),
        "document".to_string(),
        doc_id,
        audit_details.to_string(),
    );
    if let Err(err) = crate::audit::log::write_audit_event(
        &db,
        &entry.action,
        &entry.entity_type,
        &entry.entity_id,
        &entry.details,
    ) {
        warn!(error = %err, "failed to write generate_rca audit entry");
    }

    Ok(document)
}

#[tauri::command]
pub async fn generate_postmortem(
    issue_id: String,
    state: State<'_, AppState>,
) -> Result<Document, String> {
    let issue_detail = super::db::get_issue(issue_id.clone(), state.clone()).await?;

    let evidence = load_evidence(&state, &issue_id)?;
    let content_md = generate_postmortem_markdown_with_evidence(&issue_detail, &evidence);

    let doc_id = uuid::Uuid::now_v7().to_string();
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();

    let document = Document {
        id: doc_id.clone(),
        issue_id: issue_id.clone(),
        doc_type: "postmortem".to_string(),
        title: format!("Post-Mortem: {title}", title = issue_detail.issue.title),
        content_md: content_md.clone(),
        created_at: now.clone(),
        updated_at: now,
    };

    // Audit - capture document metadata
    let db = state.db.lock().map_err(|e| e.to_string())?;
    let audit_details = serde_json::json!({
        "issue_id": issue_id,
        "issue_title": issue_detail.issue.title,
        "doc_type": "postmortem",
        "doc_title": document.title,
        "content_length": content_md.len(),
        "content_preview": audit_preview(&content_md),
    });
    let entry = AuditEntry::new(
        "generate_postmortem".to_string(),
        "document".to_string(),
        doc_id,
        audit_details.to_string(),
    );
    if let Err(err) = crate::audit::log::write_audit_event(
        &db,
        &entry.action,
        &entry.entity_type,
        &entry.entity_id,
        &entry.details,
    ) {
        warn!(error = %err, "failed to write generate_postmortem audit entry");
    }

    Ok(document)
}

#[tauri::command]
pub async fn update_document(doc_id: String, content_md: String) -> Result<(), String> {
    // Documents are generated on-demand and held in memory / frontend state.
    // This is a no-op placeholder. In a future version with a documents table,
    // this would persist updates.
    if doc_id.is_empty() || content_md.is_empty() {
        return Err("doc_id and content_md are required".to_string());
    }
    Ok(())
}

#[tauri::command]
pub async fn export_document(
    title: String,
    content_md: String,
    format: String,
    output_dir: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    use std::path::PathBuf;

    // Determine the output directory
    let base_dir = if output_dir.is_empty() || output_dir == "." {
        // Try to use the Downloads directory, fall back to app data dir
        dirs::download_dir().unwrap_or_else(|| {
            let app_data = state.app_data_dir.clone();
            app_data.join("exports")
        })
    } else {
        PathBuf::from(&output_dir)
    };

    // Ensure the directory exists
    std::fs::create_dir_all(&base_dir).map_err(|e| {
        format!(
            "Failed to create export directory {}: {e}",
            base_dir.display()
        )
    })?;

    let safe_title: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();

    let output_path = match format.as_str() {
        "markdown" | "md" => {
            let path = base_dir.join(format!("{safe_title}.md"));
            exporter::export_markdown(&content_md, path.to_str().unwrap())
                .map_err(|e| e.to_string())?;
            path.to_string_lossy().to_string()
        }
        "pdf" => {
            let path = base_dir.join(format!("{safe_title}.pdf"));
            exporter::export_pdf(&content_md, &title, path.to_str().unwrap())
                .map_err(|e| e.to_string())?;
            path.to_string_lossy().to_string()
        }
        "docx" => {
            let path = base_dir.join(format!("{safe_title}.docx"));
            exporter::export_docx(&content_md, &title, path.to_str().unwrap())
                .map_err(|e| e.to_string())?;
            path.to_string_lossy().to_string()
        }
        _ => return Err(format!("Unsupported export format: {format}")),
    };

    Ok(output_path)
}

/// Max bytes of document content copied into an audit-log preview.
const AUDIT_PREVIEW_BYTES: usize = 300;

/// Preview of `content` for the audit log: at most `AUDIT_PREVIEW_BYTES` bytes,
/// cut back to a char boundary (slicing mid-character would panic), with `...`
/// appended only when something was cut.
fn audit_preview(content: &str) -> String {
    if content.len() <= AUDIT_PREVIEW_BYTES {
        return content.to_string();
    }
    let mut end = AUDIT_PREVIEW_BYTES;
    while !content.is_char_boundary(end) {
        end -= 1;
    }
    format!("{preview}...", preview = &content[..end])
}

#[cfg(test)]
mod audit_preview_tests {
    use super::audit_preview;

    #[test]
    fn short_ascii_is_unchanged() {
        assert_eq!(audit_preview("hello"), "hello");
    }

    #[test]
    fn exactly_at_limit_is_unchanged() {
        let s = "a".repeat(300);
        assert_eq!(audit_preview(&s), s);
    }

    #[test]
    fn long_ascii_is_cut_with_ellipsis() {
        let s = "a".repeat(301);
        assert_eq!(audit_preview(&s), format!("{}...", "a".repeat(300)));
    }

    #[test]
    fn multibyte_char_straddling_the_cut_does_not_panic() {
        // 299 ASCII bytes then a 3-byte em dash: byte 300 is inside the dash.
        let s = format!("{}\u{2014}tail", "a".repeat(299));
        assert!(!s.is_char_boundary(300));
        let out = audit_preview(&s);
        assert_eq!(out, format!("{}...", "a".repeat(299)));
    }
}
