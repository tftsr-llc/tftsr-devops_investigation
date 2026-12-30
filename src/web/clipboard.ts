/** Web edition stand-in for `@tauri-apps/plugin-clipboard-manager`. */

// Over plain HTTP, `navigator.clipboard` is the stand-in from insecureContext.ts.
export async function readText(): Promise<string> {
  return navigator.clipboard.readText();
}

export async function writeText(text: string): Promise<void> {
  return navigator.clipboard.writeText(text);
}
