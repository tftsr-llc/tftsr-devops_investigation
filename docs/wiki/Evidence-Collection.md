# Evidence Collection

Collect forensic evidence from a Linux or macOS system over SSH. TRCAA uploads Velociraptor, runs it once and removes it. Collecting needs the Agentic license.

1. **Settings > Evidence Targets**: add the host and user. Leave the secret empty to use your SSH agent and default keys, or name a key file, or save a password or key.
2. **Test**. For a host not yet in `known_hosts`, compare the fingerprint with the host's own before choosing **Trust this key**. A changed key is refused.
3. On an issue, open **Forensic evidence**, choose the target and what to collect, give a reason and **Collect**. Approve the request.
4. **Download** saves the plain ZIP. **View files** reads it in the app (one file up to 2 MiB). The AI cannot read an archive until you have downloaded it.

Without root (or `sudo` that asks no password) some data is missing and the collection is marked partial. Nothing is redacted in your copy.

Not yet supported: Windows targets, memory capture, cancel and progress, and AI access to archives.
