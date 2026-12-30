import { afterEach, describe, expect, it, vi } from "vitest";
import { invoke } from "../../src/web/core";

describe("terminal input in the web edition", () => {
  afterEach(() => vi.unstubAllGlobals());

  // Requests can overtake each other, which scrambles typed characters.
  it("sends a session's keystrokes one at a time, in order", async () => {
    const sent: string[] = [];
    const replies: Array<() => void> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn((_url: string, init: RequestInit) => {
        sent.push(JSON.parse(String(init.body)).data);
        return new Promise((resolve) =>
          replies.push(() => resolve(new Response("null", { status: 200 })))
        );
      })
    );
    const first = invoke("send_pty_stdin", { sessionId: "s1", data: "a" });
    const second = invoke("send_pty_stdin", { sessionId: "s1", data: "b" });
    await vi.waitFor(() => expect(sent).toEqual(["a"]));
    replies[0]();
    await first;
    await vi.waitFor(() => expect(sent).toEqual(["a", "b"]));
    replies[1]();
    await second;
  });

  it("keeps going after a keystroke fails", async () => {
    const fetch = vi
      .fn()
      .mockResolvedValueOnce(new Response('"gone"', { status: 422 }))
      .mockResolvedValueOnce(new Response("null", { status: 200 }));
    vi.stubGlobal("fetch", fetch);
    const first = invoke("send_pty_stdin", { sessionId: "s2", data: "a" });
    const second = invoke("send_pty_stdin", { sessionId: "s2", data: "b" });
    await expect(first).rejects.toBeTruthy();
    await expect(second).resolves.toBeNull();
  });
});
