/** Web edition stand-in for `@tauri-apps/plugin-dialog`. */

import { api, expectDownload, post } from "./core";

interface OpenOptions {
  multiple?: boolean;
  directory?: boolean;
  filters?: { name: string; extensions: string[] }[];
}

function pickFiles(options: OpenOptions): Promise<File[]> {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.multiple = options.multiple ?? false;
    const extensions = options.filters?.flatMap((f) => f.extensions) ?? [];
    if (extensions.length && !extensions.includes("*")) {
      input.accept = extensions.map((e) => `.${e}`).join(",");
    }
    input.onchange = () => resolve(Array.from(input.files ?? []));
    input.oncancel = () => resolve([]);
    input.click();
  });
}

export const uploadFile = async (file: File): Promise<string> =>
  (await api(`upload?name=${encodeURIComponent(file.name)}`, {
    method: "POST",
    body: file,
  })) as string;

/** Uploads the chosen files and returns their paths on the server. */
export async function open(options: OpenOptions = {}): Promise<string | string[] | null> {
  // A folder is one on the server, which a browser cannot browse.
  if (options.directory) return window.prompt("Folder path inside the TRCAA container");
  const files = await pickFiles(options);
  if (files.length === 0) return null;
  const paths = await Promise.all(files.map(uploadFile));
  return options.multiple ? paths : paths[0];
}

export async function save(options: { defaultPath?: string } = {}): Promise<string | null> {
  const name = options.defaultPath?.split("/").pop() || "download";
  const path = (await post("save-path", { name })) as string;
  expectDownload(path);
  return path;
}

export async function confirm(message: string): Promise<boolean> {
  return window.confirm(message);
}
