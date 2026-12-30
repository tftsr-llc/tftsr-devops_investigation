/** Web edition stand-in for `@tauri-apps/plugin-clipboard-manager`. */

// Browsers expose the clipboard only to HTTPS or localhost pages.
export async function readText(): Promise<string> {
  if (!navigator.clipboard) throw new Error("Paste with the keyboard: the clipboard needs HTTPS");
  return navigator.clipboard.readText();
}

export async function writeText(text: string): Promise<void> {
  if (navigator.clipboard) return navigator.clipboard.writeText(text);
  const area = document.createElement("textarea");
  area.value = text;
  document.body.appendChild(area);
  area.select();
  document.execCommand("copy");
  area.remove();
}
