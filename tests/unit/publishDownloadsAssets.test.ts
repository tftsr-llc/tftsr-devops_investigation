import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";

// The publish-downloads job mirrors Gitea release assets to the public bucket. Gitea's
// GET /releases/{id}/assets/{asset_id} returns the asset's METADATA as JSON, not the file, so a job that
// downloads from it publishes ~270-byte JSON under every installer name (4.0.1 shipped like that).
// The file itself is served from the asset's browser_download_url.
for (const file of ["auto-tag.yml", "release-beta.yml"]) {
  describe(`${file} publish-downloads`, () => {
    const text = fs.readFileSync(path.resolve(process.cwd(), ".gitea/workflows", file), "utf8");
    const job = text.slice(text.indexOf("  publish-downloads:"));

    it("downloads each asset from its browser_download_url, not the metadata endpoint", () => {
      expect(job).toContain("browser_download_url");
      expect(job).not.toMatch(/"\$API\/releases\/\$RELEASE_ID\/assets\/\$id"\s+-o/);
    });

    it("refuses to publish a file whose size differs from the release metadata", () => {
      expect(job).toMatch(/\.size/);
      expect(job).toContain("size mismatch");
    });

    it("reads the asset list from a file so a failed check stops the job", () => {
      // `... | while read` runs in a subshell: its `exit 1` would not fail the job.
      expect(job).not.toMatch(/jq -r '\.assets\[\] \| "\\\(\.id\) \\\(\.name\)"' \| while/);
    });
  });
}
