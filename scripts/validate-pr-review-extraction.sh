#!/usr/bin/env bash
# Regression test for the LLM request and reply handling in
# .gitea/workflows/pr-review.yml.
#
# Two separate bugs are covered here, and it matters which is which:
#
# 1. THE REAL ROOT CAUSE (run 6470): the request body carried no `max_tokens`,
#    so the LiteLLM gateway applied its own 4096 output-token default. The
#    configured model (bedrock-opus-5) is reasoning-enabled and spent that whole
#    budget on internal reasoning on the ~170KB review prompts, returning HTTP
#    200 with finish_reason=length and content, reasoning_content and
#    thinking_blocks ALL empty. The guards below assert the request stays
#    bounded and that truncation keeps its own distinct error message.
#
# 2. A defensive fallback (PR #241): reading only
#    `.choices[0].message.content` would miss text that legitimately arrives in
#    `reasoning_content` or `thinking_blocks[].thinking`. That fallback did NOT
#    fix run 6470 — it is kept because it is still correct behaviour.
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
# The run-6470 shape: HTTP 200, finish_reason=length, every text field empty
# because the whole output-token budget went to internal reasoning. Extraction
# must still yield "" here — the fix is max_tokens, not a new fallback field.
cat > "$WORKDIR/truncated_empty.json" <<'EOF'
{"choices":[{"finish_reason":"length","message":{"role":"assistant","content":"","reasoning_content":"","thinking_blocks":[{"type":"thinking","thinking":"","signature":"sig"}],"provider_specific_fields":null}}],"usage":{"completion_tokens":4096}}
EOF
# Truncated but partially usable: the cap was hit after some prose landed.
cat > "$WORKDIR/truncated_partial.json" <<'EOF'
{"choices":[{"finish_reason":"length","message":{"role":"assistant","content":"PARTIAL_TEXT","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":null}}],"usage":{"completion_tokens":32000}}
EOF
echo '{}' > "$WORKDIR/malformed.json"

FAILURES=0
# Counted by the helpers below so the summary line cannot drift from reality
# when cases are added or removed.
CHECKS=0
GUARDS=0
check() { # name fixture expected
  local name="$1" fixture="$2" expected="$3" got
  CHECKS=$((CHECKS + 1))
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
check "truncated-empty"        truncated_empty.json ""
check "truncated-partial"      truncated_partial.json "PARTIAL_TEXT"

# --- the request must be bounded ----------------------------------------------
# Root cause of run 6470: no max_tokens in the request body, so the gateway
# applied its 4096 default and bedrock-opus-5 spent all of it on reasoning,
# returning finish_reason=length with every text field empty. Guard against a
# regression that drops the cap again, and against the truncation failure mode
# losing its distinct name.
echo ""
echo "pr-review.yml request/diagnostic guards:"
guard() { # name test-result
  GUARDS=$((GUARDS + 1))
  if [ "$2" = "0" ]; then
    printf '  PASS  %s\n' "$1"
  else
    printf '  FAIL  %s\n' "$1"
    FAILURES=$((FAILURES + 1))
  fi
}

python3 - "$WORKFLOW" >"$WORKDIR/guards.txt" <<'PY'
import sys, yaml
doc = yaml.safe_load(open(sys.argv[1]))
step = [s for j in doc["jobs"].values() for s in j.get("steps", [])
        if "BATCH_REVIEW=$(jq" in str(s.get("run", ""))][0]
env, run = step.get("env", {}) or {}, step["run"]
mt = str(env.get("LLM_MAX_TOKENS", ""))
print("has_max_tokens_env", 0 if mt.isdigit() and int(mt) > 4096 else 1)
print("body_sends_max_tokens",
      0 if "max_tokens: $max_tokens" in run and "--argjson max_tokens" in run else 1)
print("names_truncation",
      0 if 'FINISH_REASON" = "length"' in run and "OUTPUT TRUNCATED" in run else 1)
print("truncation_prints_cap", 0 if "max_tokens=${LLM_MAX_TOKENS}" in run else 1)
PY
while read -r name result; do guard "$name" "$result"; done < "$WORKDIR/guards.txt"

if [ "$FAILURES" -ne 0 ]; then
  echo "FAILED: $FAILURES case(s)"
  exit 1
fi
echo "All ${CHECKS} extraction cases and ${GUARDS} request guards passed."
