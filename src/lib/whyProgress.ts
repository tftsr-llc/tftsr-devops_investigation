export interface WhyProgress {
  /** New 5-Whys level (1-5, or 6 once the root cause is stated). */
  level: number;
  /** "Why N: <question>" when the reply carries a header for the current or next level. */
  question: string | null;
  /** Level the reply's content belongs to (before any root-cause bump). */
  stepLevel: number;
  rootCause: boolean;
}

// Horizontal whitespace only: `\s` would let each line start rescan following blank lines (quadratic).
const HEADER = /^[ \t>#*_-]*why[ \t]*#?([1-5])\b(?:[ \t]*(?:of|\/)[ \t]*5)?[ \t*_:.\u2013\u2014-]*(.*)$/im;
const ROOT_CAUSE = /^[ \t>#*_-]*root cause identified:/im;
const MAX_SCAN = 20000;

/**
 * Interpret an assistant reply. Only a line starting with "Why N" is a marker,
 * only the current or next level is accepted (never backwards, never skipping),
 * and a line starting "Root cause identified:" is accepted once Why 5 is reached.
 * Anything after the root-cause line (the recap chain) is not scanned for headers.
 */
export function parseWhyResponse(content: string, currentLevel: number): WhyProgress {
  const text = content.slice(0, MAX_SCAN);
  const rc = ROOT_CAUSE.exec(text);
  const head = rc ? text.slice(0, rc.index) : text;

  let level = currentLevel;
  let question: string | null = null;
  if (currentLevel < 6) {
    const m = HEADER.exec(head);
    if (m) {
      const stated = Number(m[1]);
      if (stated === currentLevel || stated === currentLevel + 1) {
        level = stated;
        const q = m[2].replace(/[*_`]+/g, "").trim().slice(0, 300);
        question = `Why ${level}: ${q || "(see answer)"}`;
      }
    }
  }

  const stepLevel = level;
  const rootCause = rc !== null && level >= 5;
  if (rootCause) level = 6;
  return { level, question, stepLevel, rootCause };
}
