import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@/web/core";
import { confirm, save } from "@/web/dialog";
import { listen, resetEvents } from "@/web/event";

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

describe("web edition replacements for Tauri", () => {
  const fetchMock = vi.fn();
  beforeEach(() => {
    fetchMock.mockReset();
    vi.stubGlobal("fetch", fetchMock);
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("posts a command and returns its result", async () => {
    fetchMock.mockResolvedValue(json(200, { ok: 1 }));
    await expect(invoke("list_issues", { query: "a" })).resolves.toEqual({ ok: 1 });
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe("/api/invoke/list_issues");
    expect(init.method).toBe("POST");
    expect(JSON.parse(init.body)).toEqual({ query: "a" });
  });

  it("rejects with the backend's error value, as Tauri does", async () => {
    fetchMock.mockResolvedValue(json(422, "ENTITLEMENT_REQUIRED:AGENTIC"));
    await expect(invoke("chat_message")).rejects.toBe("ENTITLEMENT_REQUIRED:AGENTIC");
  });

  it("sends the session token as a header once signed in", async () => {
    sessionStorage.setItem("trcaa-token", "t0k");
    fetchMock.mockResolvedValue(json(200, null));
    await invoke("list_issues");
    expect(fetchMock.mock.calls[0][1].headers).toMatchObject({ authorization: "Bearer t0k" });
    sessionStorage.clear();
  });

  it("downloads a saved file once the command that wrote it succeeds", async () => {
    const clicked: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
      this: HTMLAnchorElement
    ) {
      clicked.push(this.getAttribute("download") ?? "");
    });
    URL.createObjectURL = vi.fn(() => "blob:x");
    URL.revokeObjectURL = vi.fn();
    fetchMock.mockResolvedValueOnce(json(200, "/data/web-files/1/out.txt"));
    const path = await save({ defaultPath: "out.txt" });
    fetchMock.mockResolvedValueOnce(json(200, null));
    fetchMock.mockResolvedValueOnce(new Response("data"));
    await invoke("write_text", { filePath: path });
    await vi.waitFor(() => expect(clicked).toEqual(["out.txt"]));
    expect(fetchMock.mock.calls[2][0]).toBe("/api/download?path=%2Fdata%2Fweb-files%2F1%2Fout.txt");
  });

  it("downloads an exported document instead of leaving it on the server", async () => {
    const clicked: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
      this: HTMLAnchorElement
    ) {
      clicked.push(this.getAttribute("download") ?? "");
    });
    URL.createObjectURL = vi.fn(() => "blob:x");
    URL.revokeObjectURL = vi.fn();
    fetchMock.mockResolvedValueOnce(json(200, "/data/web-files/9/export"));
    fetchMock.mockResolvedValueOnce(json(200, "/data/web-files/9/RCA.md"));
    fetchMock.mockResolvedValueOnce(new Response("doc"));
    await invoke("export_document", { title: "RCA", outputDir: "" });
    expect(JSON.parse(fetchMock.mock.calls[1][1].body).outputDir).toBe("/data/web-files/9");
    expect(clicked).toEqual(["RCA.md"]);
  });

  it("asks for confirmation in the browser", async () => {
    vi.stubGlobal("confirm", vi.fn(() => false));
    await expect(confirm("Delete?")).resolves.toBe(false);
  });

  it("delivers events over one socket and stops after unlisten", async () => {
    const sent: unknown[] = [];
    let socket: FakeSocket | undefined;
    class FakeSocket {
      static OPEN = 1;
      readyState = 1;
      onmessage: ((e: { data: string }) => void) | null = null;
      onopen: (() => void) | null = null;
      onclose: (() => void) | null = null;
      constructor() {
        // eslint-disable-next-line @typescript-eslint/no-this-alias
        socket = this;
      }
      send(data: string) {
        sent.push(JSON.parse(data));
      }
      close() {}
    }
    vi.stubGlobal("WebSocket", FakeSocket);
    resetEvents();
    const handler = vi.fn();
    const stop = await listen("model://progress", handler);
    socket?.onmessage?.({ data: JSON.stringify({ event: "model://progress", payload: 5 }) });
    expect(handler).toHaveBeenCalledWith(expect.objectContaining({ payload: 5 }));
    stop();
    expect(sent).toEqual([{ listen: "model://progress" }, { unlisten: "model://progress" }]);
  });
});
