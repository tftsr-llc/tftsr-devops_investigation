// @vitest-environment node
import { describe, expect, it } from "vitest";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import { createHash } from "node:crypto";
import path from "node:path";

const read = (file: string) => fs.readFileSync(path.resolve(process.cwd(), file), "utf8");
const SCRIPT = path.resolve(process.cwd(), "scripts/download-velociraptor.sh");

const ASSETS = [
  "darwin-amd64.gz",
  "darwin-arm64.gz",
  "linux-amd64-musl.gz",
  "linux-arm64.gz",
  "windows-amd64.exe.gz",
];

describe("Velociraptor packaging", () => {
  it("pins a version and a SHA-256 for every target", () => {
    const script = read("scripts/download-velociraptor.sh");
    expect(script).toContain('VERSION="0.77.6"');
    for (const asset of ASSETS) {
      expect(script).toMatch(new RegExp(`[0-9a-f]{64}\\s+${asset.replace(/\./g, "\\.")}`));
    }
  });

  it("refuses a download whose hash does not match and leaves nothing behind", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "velo-"));
    const source = path.join(tmp, "source");
    const dest = path.join(tmp, "dest");
    fs.mkdirSync(source);
    for (const asset of ASSETS) {
      fs.writeFileSync(path.join(source, `velociraptor-v0.77.6-${asset}`), "tampered");
    }
    const result = spawnSync("bash", [SCRIPT, dest], {
      env: { ...process.env, VELOCIRAPTOR_BASE_URL: `file://${source}` },
      encoding: "utf8",
    });
    expect(result.status).not.toBe(0);
    expect(result.stderr).toContain("checksum mismatch");
    expect(fs.readdirSync(dest)).toEqual([]);
    fs.rmSync(tmp, { recursive: true, force: true });
  });

  it("downloads and verifies every collector, then removes other versions", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "velo-"));
    const source = path.join(tmp, "source");
    const dest = path.join(tmp, "dest");
    fs.mkdirSync(source);
    fs.mkdirSync(dest);
    fs.writeFileSync(path.join(dest, "velociraptor-v0.0.1-linux-arm64.gz"), "old");
    // A copy of the script that pins the hashes of small stand-in files.
    let script = read("scripts/download-velociraptor.sh");
    const names = ASSETS.map((asset) => `velociraptor-v0.77.6-${asset}`);
    ASSETS.forEach((asset, i) => {
      fs.writeFileSync(path.join(source, names[i]), asset);
      const hash = createHash("sha256").update(asset).digest("hex");
      script = script.replace(
        new RegExp(`^[0-9a-f]{64} ${asset.replace(/\./g, "\\.")}$`, "m"),
        `${hash} ${asset}`,
      );
    });
    const copy = path.join(tmp, "download.sh");
    fs.writeFileSync(copy, script);

    const result = spawnSync("bash", [copy, dest], {
      env: { ...process.env, VELOCIRAPTOR_BASE_URL: `file://${source}` },
      encoding: "utf8",
    });

    expect(result.status).toBe(0);
    expect(fs.readdirSync(dest).sort()).toEqual([...names].sort());
    fs.rmSync(tmp, { recursive: true, force: true });
  });

  it("removes collectors left over from another version", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "velo-"));
    const stale = path.join(tmp, "velociraptor-v0.0.1-linux-arm64.gz");
    fs.writeFileSync(stale, "old");
    fs.writeFileSync(path.join(tmp, "NOTICE.md"), "keep");
    // Cleanup runs before any download, so it must work even when downloads fail.
    const result = spawnSync("bash", [SCRIPT, tmp], {
      env: { ...process.env, VELOCIRAPTOR_BASE_URL: `file://${tmp}/missing` },
    });
    expect(result.status).not.toBe(0);
    expect(fs.readdirSync(tmp)).toEqual(["NOTICE.md"]);
    fs.rmSync(tmp, { recursive: true, force: true });
  });

  it("has the tools these tests need in the CI test image", () => {
    expect(read(".gitea/workflows/test.yml")).toContain("apk add --no-cache git bash curl");
  });

  it("is valid bash", () => {
    execFileSync("bash", ["-n", SCRIPT]);
  });

  it("bundles the resource folder, which carries the license and source link", () => {
    const config = JSON.parse(read("src-tauri/tauri.conf.json"));
    expect(config.bundle.resources).toContain("resources/velociraptor/*");
    expect(read("src-tauri/resources/velociraptor/LICENSE.velociraptor.txt")).toContain(
      "GNU AFFERO GENERAL PUBLIC LICENSE",
    );
    // The whole license, not a cut-down copy: AGPL requires it to travel intact.
    const license = read("src-tauri/resources/velociraptor/LICENSE.velociraptor.txt");
    for (let section = 0; section <= 17; section++) {
      expect(license).toMatch(new RegExp(`^  ${section}\\. `, "m"));
    }
    expect(license).toContain("END OF TERMS AND CONDITIONS");
    expect(read("src-tauri/resources/velociraptor/NOTICE.md")).toContain(
      "https://github.com/Velocidex/velociraptor/tree/v0.77.6",
    );
  });

  it.each([".gitea/workflows/auto-tag.yml", ".gitea/workflows/release-beta.yml"])(
    "%s fetches the binaries before every installer build",
    (workflow) => {
      const lines = read(workflow).split("\n");
      const builds = lines.flatMap((line, i) => (line.includes("npx tauri build") ? [i] : []));
      expect(builds.length).toBeGreaterThan(0);
      let previous = 0;
      for (const build of builds) {
        const step = lines.slice(previous, build).join("\n");
        expect(step).toContain("bash scripts/download-velociraptor.sh");
        previous = build + 1;
      }
    },
  );

  it("lets the image build see the download script", () => {
    expect(read(".dockerignore").split("\n")).toContain("!scripts/download-velociraptor.sh");
  });

  it("puts the binaries and license in the web image", () => {
    const dockerfile = read("docker/tiiny/Dockerfile");
    expect(dockerfile).toContain("download-velociraptor.sh");
    expect(dockerfile).toContain("/usr/share/trcaa/velociraptor");
    expect(dockerfile).toContain("TRCAA_VELOCIRAPTOR_DIR=/usr/share/trcaa/velociraptor");
  });
});
