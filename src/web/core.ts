/** Web edition stand-in for `@tauri-apps/api/core`: commands go over HTTP. */

/** Files the user chose to save, waiting for a command to write them. */
const pendingDownloads = new Set<string>();

export function expectDownload(path: string): void {
  pendingDownloads.add(path);
}

// sessionStorage is private to one address and port; cookies are not, and every
// app on a Tiiny shares the address.
const TOKEN = "trcaa-token";

export const token = (): string | null => sessionStorage.getItem(TOKEN);
export const setToken = (value: string): void => sessionStorage.setItem(TOKEN, value);

function request(route: string, init: RequestInit = {}): Promise<Response> {
  const current = token();
  return fetch(`/api/${route}`, {
    ...init,
    headers: {
      ...(init.headers as Record<string, string> | undefined),
      ...(current ? { authorization: `Bearer ${current}` } : {}),
    },
  });
}

export async function api(route: string, init?: RequestInit): Promise<unknown> {
  const response = await request(route, init);
  const body: unknown = await response.json().catch(() => null);
  if (response.status === 401) window.dispatchEvent(new Event("trcaa:signed-out"));
  // Tauri rejects with the command's error value, so this does too.
  if (!response.ok) throw body ?? `Request failed (${response.status})`;
  return body;
}

export const post = (route: string, body: unknown): Promise<unknown> =>
  api(route, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });

// A plain link cannot carry the token, so the file is fetched and then saved.
async function download(path: string): Promise<void> {
  const response = await request(`download?path=${encodeURIComponent(path)}`);
  if (!response.ok) throw new Error("Download failed");
  const url = URL.createObjectURL(await response.blob());
  const link = document.createElement("a");
  link.setAttribute("href", url);
  link.setAttribute("download", path.split("/").pop() ?? "download");
  link.click();
  // Revoking at once can cancel the download in Firefox.
  setTimeout(() => URL.revokeObjectURL(url), 30_000);
}

// The desktop app saves a document to the Downloads folder. Here the server
// writes it to a scratch folder and the browser downloads it.
async function exportDocument(args: Record<string, unknown>): Promise<string> {
  const scratch = (await post("save-path", { name: "export" })) as string;
  const outputDir = scratch.slice(0, scratch.lastIndexOf("/"));
  const path = (await post("invoke/export_document", { ...args, outputDir })) as string;
  await download(path);
  return path;
}

/** Terminal input must arrive in the order typed; separate requests may not. */
const ORDERED = new Set(["send_pty_stdin", "resize_pty_session"]);
const queues = new Map<string, Promise<unknown>>();

function inOrder<T>(key: string, task: () => Promise<T>): Promise<T> {
  const next = (queues.get(key) ?? Promise.resolve()).then(task, task);
  queues.set(key, next);
  const forget = () => {
    if (queues.get(key) === next) queues.delete(key);
  };
  next.then(forget, forget);
  return next;
}

export async function invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  if (ORDERED.has(cmd)) {
    return inOrder(`${cmd} ${String(args.sessionId)}`, () => post(`invoke/${cmd}`, args) as Promise<T>);
  }
  if (cmd === "export_document" && !args.outputDir) return (await exportDocument(args)) as T;
  const result = (await post(`invoke/${cmd}`, args)) as T;
  const used = JSON.stringify(args);
  for (const path of pendingDownloads) {
    if (used.includes(JSON.stringify(path))) {
      pendingDownloads.delete(path);
      await download(path);
    }
  }
  return result;
}
