export interface WhyProgress {
  /** New 5-Whys level (1-5, or 6 once the root cause is stated). */
  level: number;
  /** "Why N: <question>" when the reply carries a Why header. */
  question: string | null;
  /** Level the reply's content belongs to (before any root-cause bump). */
  stepLevel: number;
  rootCause: boolean;
  /** True when the reply returned to an earlier Why. */
  revised: boolean;
}

// Horizontal whitespace only: `\s` would let each line start rescan following blank lines (quadratic).
const HEADER = /^[ \t>#*_-]*why[ \t]*#?([1-5])\b([ \t]*(?:of|\/)[ \t]*5\b)?[ \t*_:.\u2013\u2014-]*(.*)$/im;
// The user telling the assistant its answer or root cause was wrong.
const DISAGREES = /\b(wrong|incorrect|not (?:right|correct|the (?:root )?cause)|isn'?t (?:it|the)|doesn'?t (?:explain|match)|that'?s not|still (?:failing|happening|broken)|try again|go back|dig deeper)\b/i;
const ROOT_CAUSE = /^[ \t>#*_-]*root cause identified:/im;
const MAX_SCAN = 20000;

/**
 * Interpret an assistant reply. Only a line starting with "Why N" is a marker,
 * a header moves forward one level at a time (never skipping) or back to an earlier
 * level when written in the explicit "Why N of 5" form,
 * and a line starting "Root cause identified:" is accepted once Why 5 is reached.
 * Anything after the root-cause line (the recap chain) is not scanned for headers.
 */
export function parseWhyResponse(content: string, currentLevel: number, userMessage = ""): WhyProgress {
  const text = content.slice(0, MAX_SCAN);
  const rc = ROOT_CAUSE.exec(text);
  const head = rc ? text.slice(0, rc.index) : text;

  let level = currentLevel;
  let question: string | null = null;
  const m = HEADER.exec(head);
  let revised = false;
  if (m) {
    const stated = Number(m[1]);
    const explicit = m[2] !== undefined;
    // Forward: one level at a time. Back: only with the explicit "Why N of 5" form
    // and, once a root cause is recorded, only when the user said it was wrong, so a
    // recap in the same format cannot rewind a finished analysis.
    const goingBack = stated < Math.min(currentLevel, 6);
    const backAllowed =
      goingBack && explicit && (currentLevel < 6 || DISAGREES.test(userMessage.slice(0, 2000)));
    if (stated === currentLevel || stated === currentLevel + 1 || backAllowed) {
      level = stated;
      revised = backAllowed;
      const q = m[3].replace(/[*_`]+/g, "").trim().slice(0, 300);
      question = `Why ${level}: ${q || "(see answer)"}`;
    }
  }

  const stepLevel = level;
  const rootCause = rc !== null && level >= 5;
  if (rootCause) level = 6;
  return { level, question, stepLevel, rootCause, revised };
}
