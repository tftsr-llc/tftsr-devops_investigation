# Ticket Summary: Drag and drop did nothing on Log Upload (desktop)

## Description
Tauri takes dropped files before the page sees them, so the HTML drop handlers never ran in the desktop app.

## Acceptance Criteria
- Files dropped on Log Upload are listed (logs) or uploaded (images) on desktop and web.
- The window's drop protection stays on.

## Work Implemented
- `lib/fileDrop.ts` listens for Tauri's drop event; `web/fileDrop.ts` leaves the browser's own events in place.
- Dropped paths upload directly, without copying the file through the page.
- Uploading a log no longer writes beside the source file (it could overwrite `<name>.extracted.txt`); the text is kept in the app's data folder. This also applies to the chat's file picker.

## Testing Needed
- macOS, Windows and Linux builds: drop a log, a PDF, an image and several at once.
- Web edition: drop a log and an image.
- Drop or pick a PDF from a folder and confirm nothing new appears there.
