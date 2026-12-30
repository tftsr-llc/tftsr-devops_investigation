/**
 * The web edition is usually opened over plain HTTP on a LAN address. Browsers
 * then withhold `crypto.randomUUID` and `navigator.clipboard`, which the app
 * uses directly, so stand-ins are installed before the app loads.
 */

function randomUUID(): `${string}-${string}-${string}-${string}-${string}` {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 0x0f) | 0x40; // version 4
  bytes[8] = (bytes[8] & 0x3f) | 0x80; // RFC 4122 variant
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

const clipboard = {
  async writeText(text: string): Promise<void> {
    const focused = document.activeElement as HTMLElement | null;
    const area = document.createElement("textarea");
    area.value = text;
    area.readOnly = true;
    area.style.cssText = "position:fixed;top:0;left:0;opacity:0";
    const selection = document.getSelection();
    const ranges = Array.from({ length: selection?.rangeCount ?? 0 }, (_, i) => selection!.getRangeAt(i));
    document.body.appendChild(area);
    let copied = false;
    try {
      area.focus({ preventScroll: true });
      area.select();
      copied = document.execCommand("copy");
    } finally {
      area.remove();
      focused?.focus({ preventScroll: true });
      selection?.removeAllRanges();
      ranges.forEach((range) => selection?.addRange(range));
    }
    if (!copied) throw new Error("Could not copy: the clipboard needs HTTPS");
  },
  async readText(): Promise<string> {
    throw new Error("Paste with the keyboard: the clipboard needs HTTPS");
  },
};

export function installInsecureContextFallbacks(): void {
  if (!crypto.randomUUID) {
    Object.defineProperty(crypto, "randomUUID", { value: randomUUID, configurable: true });
  }
  if (!navigator.clipboard) {
    Object.defineProperty(navigator, "clipboard", { value: clipboard, configurable: true });
  }
}
