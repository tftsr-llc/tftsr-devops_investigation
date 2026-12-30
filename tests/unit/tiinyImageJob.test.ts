// @vitest-environment node
import { execFileSync } from "node:child_process";
import {
  chmodSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";

const workflow = readFileSync(".gitea/workflows/auto-tag.yml", "utf8");

/** The shell script of the image job's build-and-push step. */
function pushScript(): string {
  const job = workflow.split("\n  build-tiiny-image:\n")[1];
  const step = job.split("- name: Build and push the image\n")[1];
  const lines = step.split("        run: |\n")[1].split("\n");
  const end = lines.findIndex(
    (l) => l.trim() !== "" && !l.startsWith("          "),
  );
  const script = lines
    .slice(0, end)
    .map((l) => l.slice(10))
    .join("\n");
  // The job puts Homebrew first on PATH, which would hide the fake docker.
  const isolated = script.replace(/^export PATH=.*$/m, "");
  expect(isolated).not.toBe(script);
  return isolated;
}

// Like the colima runner: the daemon is only named by the active context, and
// contexts are stored in the config directory.
const FAKE_DOCKER = `#!/bin/sh
config=default
if [ "$1" = "--config" ]; then config=throwaway; shift 2; fi
case "$1" in
  context) echo "unix:///colima.sock"; exit 0 ;;
  login) cat >/dev/null ;;
esac
if [ "$config" = throwaway ] && [ "\${DOCKER_HOST:-}" != "unix:///colima.sock" ]; then
  echo "cannot find the daemon" >&2
  exit 1
fi
echo "$*" >> "$CALLS"
`;

describe("Tiiny image job", () => {
  let dir = "";
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  function run(tag: string): string[] {
    dir = mkdtempSync(join(tmpdir(), "tiiny-job-"));
    writeFileSync(join(dir, "docker"), FAKE_DOCKER);
    chmodSync(join(dir, "docker"), 0o755);
    const calls = join(dir, "calls");
    execFileSync("/bin/sh", ["-c", pushScript()], {
      env: {
        PATH: `${dir}:/usr/bin:/bin`,
        CALLS: calls,
        IMAGE: "registry.example/trcaa-web",
        RELEASE_TAG: tag,
        HARBOR_USER: "robot",
        HARBOR_PASSWORD: "not-a-real-password",
      },
    });
    return readFileSync(calls, "utf8").trim().split("\n");
  }

  it("pushes a stable release and latest through the runner's daemon", () => {
    const calls = run("v4.1.1");
    expect(calls).toContain("push registry.example/trcaa-web:v4.1.1");
    expect(calls).toContain("push registry.example/trcaa-web:latest");
  });

  it("does not move latest for a pre-release", () => {
    const calls = run("v4.1.1-beta.1");
    expect(calls).toContain("push registry.example/trcaa-web:v4.1.1-beta.1");
    expect(calls.join("\n")).not.toContain(":latest");
  });
});
