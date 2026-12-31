# Ticket Summary: Attachments were cut off without notice

## Description
Found by an auditor. Chat attachments were cut at 8,000 bytes without telling the user, and the cut copy was saved in history. The same review found: an empty attachment sent when the original file was unreadable, packet captures limited to 1,000 packets and 1 MB, PDF pages that failed to extract skipped, and Ollama dropping input beyond its default context window.

## Acceptance Criteria
- The whole of every attachment is read, in parts when it is too large for one request.
- Nothing is shortened or skipped silently. A failure says which file and part.

## Work Implemented
- `ai/attachments.rs`: part splitting, reading every part, combining notes, re-reading a part.
- `commands/ai.rs`: chat and log analysis use it; content comes from the stored copy; audit event before sending; `read_attachment` tool.
- `ai/ollama.rs`: `num_ctx` sized to the request; longer timeout for long prompts.
- `commands/analysis.rs`: no packet limit; oversize capture text refused; unreadable PDF pages named.
- Progress indicator on Triage; wiki.
- After security review: output-limit detection in every adapter; GenAI adapter sends the whole turn; files stay attached after a failed send; audit (with SHA-256) before sending; file text marked as data; DOCX headers, footers and notes read; blank and undecodable PDF pages named.

## Not covered (follow-ups)
- No cost confirmation, cancel or resume for very large files.
- Images are stored but never sent to a model. Logs added on Log Upload reach the chat only through `read_attachment`.
- No time limit on tshark/tcpdump.

## Testing Needed
- Attach a log larger than 1 MB, ask about a line near the end, with a cloud provider and with Ollama.
- Attach a capture with more than 1,000 packets.
- Messages saved before this change still contain cut attachments: re-attach those files.
- The database is locked while attachments are redacted.
- Small-context models can fail (visibly) on attachments near 20 KB.
