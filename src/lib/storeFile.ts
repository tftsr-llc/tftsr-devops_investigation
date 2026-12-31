import { invoke } from "@tauri-apps/api/core";

const asDataUrl = (file: File) =>
  new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result as string);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });

/** Stores a file chosen or dropped in the page and returns its full path. */
export const storeFile = async (file: File) =>
  invoke<string>("save_dropped_file", { fileName: file.name, base64Content: await asDataUrl(file) });
