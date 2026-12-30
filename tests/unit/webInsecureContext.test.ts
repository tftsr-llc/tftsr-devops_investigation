import { afterEach, describe, expect, it, vi } from "vitest";
import { installInsecureContextFallbacks } from "../../src/web/insecureContext";

// Over plain HTTP the browser provides neither randomUUID nor the clipboard.
const insecureCrypto = { getRandomValues: crypto.getRandomValues.bind(crypto) };

describe("web edition over plain HTTP", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("provides version 4 UUIDs", () => {
    vi.stubGlobal("crypto", { ...insecureCrypto });
    vi.stubGlobal("navigator", {});
    installInsecureContextFallbacks();
    const ids = new Set(Array.from({ length: 50 }, () => crypto.randomUUID()));
    expect(ids.size).toBe(50);
    for (const id of ids) {
      expect(id).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
    }
  });

  it("copies text through a hidden field", async () => {
    vi.stubGlobal("crypto", { ...insecureCrypto });
    vi.stubGlobal("navigator", {});
    let copied = "";
    document.execCommand = vi.fn(() => {
      copied = (document.activeElement as HTMLTextAreaElement).value;
      return true;
    });
    installInsecureContextFallbacks();
    await navigator.clipboard.writeText("kubectl get pods");
    expect(copied).toBe("kubectl get pods");
    expect(document.querySelector("textarea")).toBeNull();
    await expect(navigator.clipboard.readText()).rejects.toThrow("HTTPS");
  });

  it("leaves no field behind when copying fails", async () => {
    vi.stubGlobal("crypto", { ...insecureCrypto });
    vi.stubGlobal("navigator", {});
    document.execCommand = vi.fn(() => {
      const area = document.activeElement as HTMLTextAreaElement;
      // Off the layout, so the page does not jump.
      expect(area.style.position).toBe("fixed");
      throw new Error("blocked");
    });
    installInsecureContextFallbacks();
    await expect(navigator.clipboard.writeText("secret")).rejects.toThrow("blocked");
    expect(document.querySelector("textarea")).toBeNull();
  });

  it("leaves a secure context alone", () => {
    const randomUUID = () => "native";
    const clipboard = { writeText: vi.fn() };
    vi.stubGlobal("crypto", { randomUUID });
    vi.stubGlobal("navigator", { clipboard });
    installInsecureContextFallbacks();
    expect(crypto.randomUUID).toBe(randomUUID);
    expect(navigator.clipboard).toBe(clipboard);
  });
});
