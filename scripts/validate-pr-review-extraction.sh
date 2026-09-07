#!/usr/bin/env bash
# Regression test for the LLM reply extraction in .gitea/workflows/pr-review.yml.
#
# Background: the workflow used to read only `.choices[0].message.content`.
# The configured model (bedrock-opus-5) is reasoning-enabled and can return its
# text in `reasoning_content` or `thinking_blocks[].thinking` instead, so a
# valid HTTP 200 response was misreported as "Empty content in batch N
# response" and failed the job (PR #240, run 6465).
#
# This test parses the jq program out of the workflow YAML — so it exercises
# exactly the string bash receives after YAML unescaping, not a copy that can
# drift — and runs it against offline fixtures. No network, no API key.
#
# Usage: scripts/validate-pr-review-extraction.sh
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORKFLOW="$REPO_ROOT/.gitea/workflows/pr-review.yml"
WORKDIR="$(mktemp -d)"
trap 'rm -rf "$WORKDIR"' EXIT

command -v jq >/dev/null || { echo "jq is required"; exit 1; }
command -v python3 >/dev/null || { echo "python3 is required"; exit 1; }

# --- pull the jq program out of the workflow, post-YAML-parse -----------------
python3 - "$WORKFLOW" "$WORKDIR/extract.jq" <<'PY'
import re, sys, yaml
workflow, out = sys.argv[1], sys.argv[2]
doc = yaml.safe_load(open(workflow))
runs = [
    step["run"]
    for job in doc["jobs"].values()
    for step in job.get("steps", [])
    if "BATCH_REVIEW=$(jq" in str(step.get("run", ""))
]
if len(runs) != 1:
    sys.exit(f"expected exactly 1 extraction step, found {len(runs)}")
m = re.search(r"BATCH_REVIEW=\$\(jq -r '(.*?)' /tmp/llm_response\.json\)", runs[0], re.S)
if not m:
    sys.exit("could not locate the BATCH_REVIEW jq program in the workflow")
open(out, "w").write(m.group(1))
PY

# --- fixtures: one per shape the endpoint can return -------------------------
cat > "$WORKDIR/content.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"CONTENT_TEXT","reasoning_content":"","thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
cat > "$WORKDIR/reasoning.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":null,"reasoning_content":"REASONING_TEXT","thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
cat > "$WORKDIR/thinking.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"","reasoning_content":null,"thinking_blocks":[{"type":"thinking","thinking":"TB_ONE","signature":"sig"},{"type":"thinking","thinking":"TB_TWO","signature":"sig"}],"provider_specific_fields":null}}]}
EOF
cat > "$WORKDIR/provider_fields.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"   ","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":{"reasoningContentBlocks":[{"reasoningText":{"text":"PSF_TEXT","signature":"sig"}}]}}}]}
EOF
cat > "$WORKDIR/all_empty.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"","reasoning_content":null,"thinking_blocks":[{"type":"thinking","thinking":"   ","signature":"sig"}],"provider_specific_fields":{"reasoningContentBlocks":[{"reasoningText":{"text":"","signature":"sig"}}]}}}]}
EOF
echo '{}' > "$WORKDIR/malformed.json"

FAILURES=0
check() { # name fixture expected
  local name="$1" fixture="$2" expected="$3" got
  got="$(jq -r -f "$WORKDIR/extract.jq" "$WORKDIR/$fixture" 2>/dev/null || true)"
  if [ "$got" = "$expected" ]; then
    printf '  PASS  %-24s -> %s\n' "$name" "${got:-<empty>}"
  else
    printf '  FAIL  %-24s expected %q got %q\n' "$name" "$expected" "$got"
    FAILURES=$((FAILURES + 1))
  fi
}

echo "pr-review.yml LLM text extraction:"
check "content-only"           content.json         "CONTENT_TEXT"
check "reasoning_content-only" reasoning.json       "REASONING_TEXT"
check "thinking_blocks-only"   thinking.json        "$(printf 'TB_ONE\n\nTB_TWO')"
check "provider_fields-only"   provider_fields.json "PSF_TEXT"
check "all-empty"              all_empty.json       ""
check "malformed-no-choices"   malformed.json       ""

if [ "$FAILURES" -ne 0 ]; then
  echo "FAILED: $FAILURES case(s)"
  exit 1
fi
echo "All 6 extraction cases passed."
