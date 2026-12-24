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
#
# NON-VACUITY: every guard below has been checked by reverting its fix and
# confirming it FAILS. Recorded so the next change to this file can re-run the
# same reverts instead of re-deriving them:
#   - restore the old `grep -q "REQUEST CHANGES"` whole-body phrase search
#     -> prose-mention-{does-not-vote,not-escalated},
#        fenced-quote-{does-not-vote,not-escalated} FAIL (4)
#   - tighten VERDICT_RE_HEAD to '^\*\*Verdict\*\*: ' (drop leading-whitespace,
#     bullet and bold-variant tolerance)
#     -> bold-indented-{variant-detected,not-plain-approve} FAIL (2)
#   - tighten VERDICT_RE_HEAD to something that never matches
#     -> 8 FAIL, including real-verdict-line-still-votes and
#        real-verdict-not-false-approve. This is the DANGEROUS direction: an
#        over-tight pattern silently posts every blocking review as a clean
#        APPROVE, so it must be caught, not just the over-loose one.
#   - drop the code-fence stripping and match raw $BATCH_REVIEW
#     -> fenced-quote-{does-not-vote,not-escalated} FAIL (2)
#   - make the truncation floor unconditional (remove the
#     `[ "$OVERALL_VERDICT" = "APPROVE" ]` test)
#     -> xbatch-trunc-{keeps-request-changes,no-soften-to-awc} FAIL (2)
#   - revert VERDICT_RE_TAIL to the original '[*_`".[:space:]]*$' (emphasis,
#     quote, period and whitespace only — no trailing rationale)
#     -> rc-trailing-{dash,paren,comma}-{votes,not-approve},
#        awc-trailing-dash-{votes,not-approve},
#        xbatch-monotonic-{rc-then-approve,not-softened,approve-then-rc,
#        order-independent,awc-kept,awc-not-approve} FAIL (14). This is the
#        silent-approval direction again: a genuine "**Verdict**: REQUEST
#        CHANGES — three blockers" voted for NOTHING and posted as APPROVE.
#   - add a bare-`APPROVE` arm to the aggregation (after the AWC arm)
#     -> zerotext-trunc-{not-bare-approve,verdict-floored},
#        xbatch-monotonic-{rc-then-approve,not-softened,awc-kept,
#        awc-not-approve} FAIL (6). Aggregation must stay ESCALATE-ONLY.
#   - add that bare-`APPROVE` arm BEFORE the AWC arm instead
#     -> the same 6 plus bold-indented-{variant-detected,not-plain-approve} and
#        awc-trailing-dash-{votes,not-approve} FAIL (10) — because under the
#        separator-gated tail a bare "APPROVE" pattern also matches
#        "APPROVE WITH COMMENTS", so check ORDER is load-bearing.
#
# Assertions MUST go through the present()/absent() wrappers. A bare `grep`
# under `set -e` aborts the script before `guard` can record a FAIL, which is
# how two guards here once passed falsely.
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

# --- truncation must never post as a clean APPROVE ----------------------------
# The aggregate verdict is grep-derived from the returned text. A batch cut off
# by finish_reason=length loses its trailing "**Verdict**" line, so it matches
# neither "REQUEST CHANGES" nor "APPROVE WITH COMMENTS" and contributes nothing
# — leaving OVERALL_VERDICT at its initial "APPROVE". A review that never
# finished would then be posted as an approval. These cases actually EXECUTE the
# workflow's analyze block against fixtures with curl stubbed out, so they fail
# if the verdict-forcing logic or the banner is removed.
echo ""
echo "pr-review.yml truncation verdict policy (replayed run block):"

python3 - "$WORKFLOW" "$WORKDIR/analyze.sh" "$WORKDIR/sandbox" <<'PY'
import sys, yaml
workflow, out, sandbox = sys.argv[1], sys.argv[2], sys.argv[3]
doc = yaml.safe_load(open(workflow))
steps = [s for j in doc["jobs"].values() for s in j.get("steps", [])
         if "BATCH_REVIEW=$(jq" in str(s.get("run", ""))]
if len(steps) != 1:
    sys.exit(f"expected exactly 1 analyze step, found {len(steps)}")
# Redirect the step's absolute /tmp paths into a sandbox so the replay cannot
# clobber a real run's files, and drop the inter-batch sleep.
body = steps[0]["run"].replace("/tmp/", sandbox + "/").replace("sleep 2", ":")
open(out, "w").write(body)
PY

replay_fixtures() { # fixture... (one per batch, in order) -> writes $WORKDIR/sandbox/pr_review.txt
  local batch_count=$#
  rm -rf "$WORKDIR/sandbox" "$WORKDIR/bin"
  mkdir -p "$WORKDIR/sandbox" "$WORKDIR/bin"
  # curl stub: honour -o <path>, drop the Nth fixture there on the Nth call
  # (one call per batch), report HTTP 200. Per-batch fixtures matter because the
  # interesting truncation cases are MIXED — one batch truncates while the
  # others return clean text, which is what lets a lost batch hide behind an
  # otherwise-green aggregate verdict.
  {
    echo '#!/usr/bin/env bash'
    echo 'out=""; while [ $# -gt 0 ]; do [ "$1" = "-o" ] && { out="$2"; shift; }; shift; done'
    printf 'c=%q\n' "$WORKDIR/bin/.callcount"
    echo 'n=$(( $(cat "$c" 2>/dev/null || echo 0) + 1 )); printf %s "$n" > "$c"'
    echo 'case "$n" in'
    local n=0 f
    for f in "$@"; do
      n=$((n + 1))
      printf '  %d) cp %q "$out" ;;\n' "$n" "$WORKDIR/$f"
    done
    printf '  *) cp %q "$out" ;;\n' "$WORKDIR/$1"
    echo 'esac'
    echo 'printf 200'
  } > "$WORKDIR/bin/curl"
  chmod +x "$WORKDIR/bin/curl"
  : > "$WORKDIR/sandbox/pr_files.txt"
  : > "$WORKDIR/sandbox/pr_comments.txt"
  echo "index" > "$WORKDIR/sandbox/codebase_index.txt"
  for n in $(seq 1 "$batch_count"); do
    echo "file contents" > "$WORKDIR/sandbox/pr_batch_$(printf '%03d' "$n").txt"
  done
  PATH="$WORKDIR/bin:$PATH" \
  LITELLM_URL="http://stub" LITELLM_API_KEY="stub" LLM_MAX_TOKENS="32000" \
  PR_TITLE="t" PR_NUMBER="0" PR_BODY="b" BATCH_COUNT="$batch_count" \
    bash "$WORKDIR/analyze.sh" >"$WORKDIR/replay.log" 2>&1 || true
}

replay_truncated() { # fixture batch_count -> same fixture for every batch
  local fixture="$1" batch_count="$2" args=() n
  for n in $(seq 1 "$batch_count"); do args+=("$fixture"); done
  replay_fixtures "${args[@]}"
}

# Assertions on the replayed review body. Wrapped so a non-match records a FAIL
# instead of aborting the script under `set -e` — a guard that can only ever be
# reached on success is not a guard.
present() { # name pattern  (grep -E on $REVIEW)
  local name="$1" pat="$2"
  if grep -Eqi -- "$pat" <<<"$REVIEW"; then guard "$name" 0; else guard "$name" 1; fi
}
absent() { # name pattern
  local name="$1" pat="$2"
  if grep -Eqi -- "$pat" <<<"$REVIEW"; then guard "$name" 1; else guard "$name" 0; fi
}

# 1 batch, truncated with partial text that never reached its **Verdict** line.
replay_truncated truncated_partial.json 1
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "truncated-partial-text-kept"     "PARTIAL_TEXT"
present "truncation-banner-in-body"       "OUTPUT TRUNCATED"
present "truncated-verdict-not-clean"     "APPROVE WITH COMMENTS"

# Multi-batch: this is where the silent downgrade was actually observable — the
# aggregate footer prints "**Overall Verdict**: APPROVE" for a review that was
# cut off mid-sentence. Assert the footer is no longer a bare approval and that
# the truncated batch is counted.
replay_truncated truncated_partial.json 2
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
absent  "truncated-not-bare-approve"      '^\*\*Overall Verdict\*\*: APPROVE$'
present "truncated-count-in-footer"       "2 truncated"

# A REQUEST CHANGES that did survive truncation must NOT be softened.
#
# The assertion is anchored to the aggregate FOOTER line, not to the phrase
# anywhere in $REVIEW. Asserting the bare phrase made this guard vacuous: the
# fixture's own body contains "REQUEST CHANGES", so `present` matched the
# echoed batch text and passed no matter what the aggregation decided — it
# could not fail even with the floor logic deleted.
cat > "$WORKDIR/truncated_request_changes.json" <<'EOF'
{"choices":[{"finish_reason":"length","message":{"role":"assistant","content":"PARTIAL_TEXT\n**Verdict**: REQUEST CHANGES","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
replay_truncated truncated_request_changes.json 1
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "truncation-never-softens-verdict" '^\*\*Overall Verdict\*\*: REQUEST CHANGES$'
absent  "truncation-not-softened-to-awc"  '^\*\*Overall Verdict\*\*: APPROVE WITH COMMENTS$'

# The cross-batch shape is what the floor's "$OVERALL_VERDICT" = "APPROVE"
# condition actually guards: batch 1 lands a real REQUEST CHANGES, batch 2 then
# truncates. Within a single batch the floor runs BEFORE the verdict match, so
# the match wins regardless; only here can an unconditional floor overwrite a
# blocking verdict recorded by an EARLIER batch and silently soften the review.
replay_fixtures truncated_request_changes.json truncated_partial.json
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "xbatch-trunc-keeps-request-changes" '^\*\*Overall Verdict\*\*: REQUEST CHANGES$'
absent  "xbatch-trunc-no-soften-to-awc"      '^\*\*Overall Verdict\*\*: APPROVE WITH COMMENTS$'

# Control: a clean, complete APPROVE must still be reported as a clean APPROVE —
# otherwise the guards above would pass simply because nothing can ever approve.
cat > "$WORKDIR/clean_approve.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"No findings.\n**Verdict**: APPROVE","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
replay_truncated clean_approve.json 2
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "clean-approve-still-clean"       '^\*\*Overall Verdict\*\*: APPROVE$'
absent  "clean-approve-has-no-banner"     "OUTPUT TRUNCATED"

# ZERO-TEXT truncation — the shape production run 6470 actually hit. The model
# burned the whole output budget on internal reasoning and returned
# finish_reason=length with every text field empty, so the batch lands in the
# empty-text arm. Originally the truncated counter and the verdict floor lived
# ONLY in the partial-text arm, so this — the case where the batch is lost
# entirely — was recorded as a plain failure: the footer said "0 truncated" and
# the aggregate verdict stayed a clean APPROVE. Mixed batches are what make it
# observable (an all-empty run aborts the job with "All batches failed"), so
# replay batch 1 truncated-empty and batch 2 clean, and assert the lost batch
# cannot hide behind the clean one.
replay_fixtures truncated_empty.json clean_approve.json
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
absent  "zerotext-trunc-not-bare-approve"  '^\*\*Overall Verdict\*\*: APPROVE$'
present "zerotext-trunc-verdict-floored"   '^\*\*Overall Verdict\*\*: APPROVE WITH COMMENTS$'
present "zerotext-trunc-counted"           '1 truncated'
absent  "zerotext-trunc-not-zero-counted"  '0 truncated'
present "zerotext-trunc-footer-explains"   'truncated mid-review'
# BATCH_FAILED accounting is unchanged by the floor: a zero-text batch is still
# a failed batch, it is now ALSO a counted truncated one.
present "zerotext-trunc-still-failed"      '1 batch\(es\) failed'

# --- verdict must come from the anchored **Verdict** line, not a phrase grep ---
# The aggregate used to be `grep -q "REQUEST CHANGES"` over each batch's whole
# body, so any MENTION of the phrase voted. PR #242 hit it: both batches ended
# in "**Verdict**: APPROVE", 0 WARNINGs, 0 failed, 0 truncated — and the posted
# aggregate was REQUEST CHANGES, because the review discussed the string. These
# cases pin both directions: prose/quotes must not vote, and a genuine anchored
# line must still vote. The second direction is the one that matters most — an
# over-tightened pattern that never matches would silently recreate the
# false-APPROVE bug the truncation floor exists to prevent, and would do it
# while every other guard here stayed green.
echo ""
echo "pr-review.yml verdict anchoring (replayed run block):"

# (a) The phrase in ORDINARY PROSE must not vote. The real verdict is APPROVE.
cat > "$WORKDIR/prose_mentions_rc.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"The old code grepped the body, so we should not force REQUEST CHANGES here.\nNothing blocking found.\n**Verdict**: APPROVE","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
replay_truncated prose_mentions_rc.json 2
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "prose-mention-body-kept"        'we should not force REQUEST CHANGES here'
present "prose-mention-does-not-vote"    '^\*\*Overall Verdict\*\*: APPROVE$'
absent  "prose-mention-not-escalated"    '^\*\*Overall Verdict\*\*: REQUEST CHANGES$'

# (b) THE CRITICAL DIRECTION: a genuine anchored REQUEST CHANGES line must still
# vote. If the pattern is tightened until it stops matching real model output,
# every blocking review silently posts as a clean APPROVE.
cat > "$WORKDIR/real_request_changes.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"CRITICAL: unbounded allocation.\n**Verdict**: REQUEST CHANGES","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
replay_truncated real_request_changes.json 2
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "real-verdict-line-still-votes"  '^\*\*Overall Verdict\*\*: REQUEST CHANGES$'
absent  "real-verdict-not-false-approve" '^\*\*Overall Verdict\*\*: APPROVE$'

# (c) A verdict line QUOTED inside a fenced code block must not vote. Any review
# OF this workflow (or of the docs/tests naming the vocabulary) quotes one.
cat > "$WORKDIR/fenced_verdict.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"The workflow documents this shape:\n\n```\n**Verdict**: REQUEST CHANGES\n```\n\nThat example is illustrative only.\n**Verdict**: APPROVE","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
replay_truncated fenced_verdict.json 2
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "fenced-quote-body-kept"         '```'
present "fenced-quote-does-not-vote"     '^\*\*Overall Verdict\*\*: APPROVE$'
absent  "fenced-quote-not-escalated"     '^\*\*Overall Verdict\*\*: REQUEST CHANGES$'

# (d) Shape tolerance: the "**Verdict:** X" bold variant, indented the way the
# prompt's own example is, must still be detected. The prompt emits its example
# indented three spaces and models copy that, so intolerance here is the same
# silent-approval failure as (b).
cat > "$WORKDIR/bold_indented_awc.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"WARNING: naming nit.\n   **Verdict:** APPROVE WITH COMMENTS","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
replay_truncated bold_indented_awc.json 2
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "bold-indented-variant-detected" '^\*\*Overall Verdict\*\*: APPROVE WITH COMMENTS$'
absent  "bold-indented-not-plain-approve" '^\*\*Overall Verdict\*\*: APPROVE$'

# (d2) HEADING / BLOCKQUOTE PREFIXES — models also render the verdict as an ATX
# heading (`### **Verdict**: X`) or quote it (`> **Verdict**: X`). The original
# head only tolerated whitespace and a list bullet, so both shapes voted for
# nothing and the aggregate silently stayed APPROVE — the same silent-approval
# miss as (b) and (e). `[#>]*` in VERDICT_RE_HEAD closes it. `Overall Verdict`
# still cannot match even when quoted, so the footer cannot feed itself back in.
cat > "$WORKDIR/heading_rc.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"WARNING: schema break.\n### **Verdict**: REQUEST CHANGES","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
replay_truncated heading_rc.json 2
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "heading-verdict-votes" '^\*\*Overall Verdict\*\*: REQUEST CHANGES$'
absent  "heading-verdict-not-approve" '^\*\*Overall Verdict\*\*: APPROVE$'

cat > "$WORKDIR/quoted_rc.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"WARNING: schema break.\n> **Verdict**: REQUEST CHANGES","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
replay_truncated quoted_rc.json 2
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "quoted-verdict-votes" '^\*\*Overall Verdict\*\*: REQUEST CHANGES$'
absent  "quoted-verdict-not-approve" '^\*\*Overall Verdict\*\*: APPROVE$'

# (e) TRAILING RATIONALE — the regression PR #242's own anchoring introduced.
# The first tail was '[*_`".[:space:]]*$', which tolerated only emphasis chars,
# a quote, a period and whitespace after the verdict VALUE. Models routinely
# append a reason on the same line ("— three blockers below", "(see BLOCKER 1)",
# ", blocking on the schema"), and every one of those genuine BLOCKING lines
# failed the full-line match, voted for nothing, and left the aggregate at its
# initial clean "APPROVE". The tail is now permissive but SEPARATOR-GATED:
# '([^[:alnum:]].*)?$' — trailing text must start with a non-alphanumeric, which
# is what still keeps APPROVE-prefixed words from matching. Guards (a) and (c)
# above re-confirm prose and fenced quotes still cannot vote under the looser
# tail, and the "**Overall Verdict**" footer still cannot feed itself back in
# (the label is part of the HEAD, unchanged).
cat > "$WORKDIR/rc_trailing_dash.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"CRITICAL: unbounded allocation.\n**Verdict**: REQUEST CHANGES — three blockers below","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
replay_truncated rc_trailing_dash.json 2
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "rc-trailing-dash-votes"        '^\*\*Overall Verdict\*\*: REQUEST CHANGES$'
absent  "rc-trailing-dash-not-approve"  '^\*\*Overall Verdict\*\*: APPROVE$'

cat > "$WORKDIR/rc_trailing_paren.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"CRITICAL: schema drift.\n**Verdict**: REQUEST CHANGES (see BLOCKER 1)","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
replay_truncated rc_trailing_paren.json 2
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "rc-trailing-paren-votes"       '^\*\*Overall Verdict\*\*: REQUEST CHANGES$'
absent  "rc-trailing-paren-not-approve" '^\*\*Overall Verdict\*\*: APPROVE$'

cat > "$WORKDIR/rc_trailing_comma.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"CRITICAL: missing bound.\n**Verdict**: REQUEST CHANGES, blocking on the schema","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
replay_truncated rc_trailing_comma.json 2
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "rc-trailing-comma-votes"       '^\*\*Overall Verdict\*\*: REQUEST CHANGES$'
absent  "rc-trailing-comma-not-approve" '^\*\*Overall Verdict\*\*: APPROVE$'

# AWC with trailing rationale must land on APPROVE WITH COMMENTS, not a bare
# APPROVE. This also exercises the check ORDER: under the permissive tail a bare
# "APPROVE" pattern matches this line too, so an APPROVE arm placed before the
# AWC arm (or added at all) would report it as a clean approval.
cat > "$WORKDIR/awc_trailing_dash.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"WARNING: naming nit.\n**Verdict**: APPROVE WITH COMMENTS — minor nits","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
replay_truncated awc_trailing_dash.json 2
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "awc-trailing-dash-votes"       '^\*\*Overall Verdict\*\*: APPROVE WITH COMMENTS$'
absent  "awc-trailing-dash-not-approve" '^\*\*Overall Verdict\*\*: APPROVE$'

# (f) CROSS-BATCH MONOTONICITY — harshest wins, a later plain APPROVE can never
# soften it. This is the invariant the permissive tail makes fragile: because a
# bare-APPROVE pattern now also matches "APPROVE WITH COMMENTS", the obvious
# "fix" of adding an explicit APPROVE arm would both mis-classify AWC lines and
# make the aggregate depend on batch order. The workflow keeps aggregation
# ESCALATE-ONLY (no bare-APPROVE assignment at all), and these two replays pin
# it in BOTH orders so the guard cannot pass by accident of ordering.
cat > "$WORKDIR/plain_approve_only.json" <<'EOF'
{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"No findings in this batch.\n**Verdict**: APPROVE","reasoning_content":null,"thinking_blocks":[],"provider_specific_fields":null}}]}
EOF
# batch 1 blocks (with trailing rationale), batch 2 approves -> must stay blocked
replay_fixtures rc_trailing_dash.json plain_approve_only.json
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "xbatch-monotonic-rc-then-approve"  '^\*\*Overall Verdict\*\*: REQUEST CHANGES$'
absent  "xbatch-monotonic-not-softened"     '^\*\*Overall Verdict\*\*: APPROVE$'
absent  "xbatch-monotonic-not-softened-awc" '^\*\*Overall Verdict\*\*: APPROVE WITH COMMENTS$'
# reverse order: batch 1 approves, batch 2 blocks -> same aggregate
replay_fixtures plain_approve_only.json rc_trailing_dash.json
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "xbatch-monotonic-approve-then-rc"  '^\*\*Overall Verdict\*\*: REQUEST CHANGES$'
absent  "xbatch-monotonic-order-independent" '^\*\*Overall Verdict\*\*: APPROVE$'
# AWC must likewise survive a following plain APPROVE.
replay_fixtures awc_trailing_dash.json plain_approve_only.json
REVIEW="$(cat "$WORKDIR/sandbox/pr_review.txt" 2>/dev/null || true)"
present "xbatch-monotonic-awc-kept"         '^\*\*Overall Verdict\*\*: APPROVE WITH COMMENTS$'
absent  "xbatch-monotonic-awc-not-approve"  '^\*\*Overall Verdict\*\*: APPROVE$'

if [ "$FAILURES" -ne 0 ]; then
  echo "FAILED: $FAILURES case(s)"
  exit 1
fi
echo "All ${CHECKS} extraction cases and ${GUARDS} request guards passed."
