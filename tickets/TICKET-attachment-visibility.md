# Ticket Summary: Images and Log Upload files never reached the model

## Description
Follow-up to the attachment truncation audit finding. Images were stored but never sent to any model. The Log Upload page passed bare file names where paths are required, so its uploads could not succeed, and chat only sent files attached in the chat.

## Acceptance Criteria
- Images reach models that accept them; otherwise the message says which were left out.
- Logs and images added on Log Upload upload successfully and are read by chat.
- A removed file is not sent.

## Work Implemented
- Image support in the OpenAI-compatible, Anthropic, Gemini, Mistral, Ollama and Tiiny request formats; audit with SHA-256.
- Log Upload stores files before uploading; new `save_dropped_file`, `delete_log_file`.
- Chat includes logs added since the last message; applied redactions are honoured.
- Triage accepts images and warns they cannot be redacted.

## Testing Needed
- Attach a screenshot and ask about its text, with each provider in use.
- Upload a log, a PDF and an image on Log Upload, then ask about them in chat.

## Not covered (follow-ups)
- Drag and drop onto Log Upload does nothing in the desktop app (Tauri drag-drop setting); use click to browse.
- The PII approve/reject toggles on Log Upload are not applied (no page calls `apply_redactions`). Chat still redacts by settings.
- Stored copies are not removed when a whole issue is deleted.
