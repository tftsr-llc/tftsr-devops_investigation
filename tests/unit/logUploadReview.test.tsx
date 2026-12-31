import { describe, it, expect, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import LogUpload from "@/pages/LogUpload";
import {
  uploadLogFileCmd,
  uploadImageAttachmentCmd,
  detectPiiCmd,
  applyRedactionsCmd,
  getIssueCmd,
} from "@/lib/tauriCommands";

vi.mock("@/lib/storeFile", () => ({ storeFile: vi.fn(async (f: File) => `/stored/${f.name}`) }));
vi.mock("@/lib/fileDrop", () => ({ onFileDrop: vi.fn(async () => () => {}) }));
vi.mock("@/lib/tauriCommands", () => ({
  uploadLogFileCmd: vi.fn(async (_issue: string, path: string) => {
    const name = path.split("/").pop();
    return { id: name, file_name: name, file_size: 1 };
  }),
  uploadImageAttachmentCmd: vi.fn(async () => ({ id: "g1", file_name: "s.png", file_size: 1 })),
  uploadPasteImageCmd: vi.fn(),
  listImageAttachmentsCmd: vi.fn(async () => []),
  deleteImageAttachmentCmd: vi.fn(),
  getImageAttachmentDataCmd: vi.fn(async () => ""),
  deleteLogFileCmd: vi.fn(),
  detectPiiCmd: vi.fn(),
  applyRedactionsCmd: vi.fn(async () => ({})),
  getIssueCmd: vi.fn(async () => ({ log_files: [] })),
}));

const span = (id: string, original: string) => ({
  id,
  pii_type: "ip_address",
  start: 0,
  end: original.length,
  original,
  replacement: "[IPv4]",
});

const page = () => {
  const view = render(
    <MemoryRouter initialEntries={["/issue/i1/logs"]}>
      <Routes>
        <Route path="/issue/:id/logs" element={<LogUpload />} />
      </Routes>
    </MemoryRouter>
  );
  const [logs, images] = Array.from(view.container.querySelectorAll('input[type="file"]'));
  return { logs, images };
};

const continueButton = () =>
  screen.getByRole("button", { name: /continue to triage/i }) as HTMLButtonElement;

async function uploadTwoLogs() {
  const { logs } = page();
  fireEvent.change(logs, {
    target: { files: [new File(["x"], "a.log"), new File(["x"], "b.log")] },
  });
  fireEvent.click(screen.getByRole("button", { name: /upload files/i }));
  fireEvent.click(await screen.findByRole("button", { name: /detect pii/i }));
}

const toggle = (region: HTMLElement) => within(region).getByRole("switch") as HTMLButtonElement;

describe("Log Upload PII review", () => {
  beforeEach(() => {
    vi.mocked(applyRedactionsCmd).mockClear();
    vi.mocked(detectPiiCmd).mockImplementation(async (id: string) => ({
      log_file_id: id,
      detections: [span(`${id}-1`, id === "a.log" ? "10.0.0.1" : "10.0.0.2")],
      total_pii_found: 1,
    }));
  });

  it("checks every file and redacts what was found until told otherwise", async () => {
    await uploadTwoLogs();
    await screen.findByText("10.0.0.2");
    expect(screen.getByText("10.0.0.1")).toBeTruthy();
    expect(applyRedactionsCmd).toHaveBeenCalledWith("a.log", ["a.log-1"]);
    expect(applyRedactionsCmd).toHaveBeenCalledWith("b.log", ["b.log-1"]);
    expect(uploadLogFileCmd).toHaveBeenCalledTimes(2);
    await waitFor(() => expect(continueButton().disabled).toBe(false));
  });

  it("saves each approve or keep choice for the file it belongs to", async () => {
    await uploadTwoLogs();
    const second = await screen.findByRole("region", { name: "b.log" });
    vi.mocked(applyRedactionsCmd).mockClear();
    fireEvent.click(within(second).getByRole("switch"));
    await waitFor(() => expect(applyRedactionsCmd).toHaveBeenCalledWith("b.log", []));
    await waitFor(() => expect(toggle(second).disabled).toBe(false));
    fireEvent.click(toggle(second));
    await waitFor(() => expect(applyRedactionsCmd).toHaveBeenLastCalledWith("b.log", ["b.log-1"]));
    expect(applyRedactionsCmd).not.toHaveBeenCalledWith("a.log", expect.anything());
  });

  it("puts the switch back and says so when a choice cannot be saved", async () => {
    await uploadTwoLogs();
    const second = await screen.findByRole("region", { name: "b.log" });
    vi.mocked(applyRedactionsCmd).mockRejectedValueOnce("disk full");
    fireEvent.click(within(second).getByRole("switch"));
    await screen.findByText(/disk full/);
    expect(within(second).getByRole("switch").getAttribute("aria-checked")).toBe("true");
  });

  it("lets you continue with screenshots only", async () => {
    const { images } = page();
    expect(continueButton().disabled).toBe(true);
    fireEvent.change(images, {
      target: { files: [new File(["x"], "s.png", { type: "image/png" })] },
    });
    await waitFor(() => expect(uploadImageAttachmentCmd).toHaveBeenCalled());
    await waitFor(() => expect(continueButton().disabled).toBe(false));
  });

  it("takes one choice at a time, so a failed save cannot hide another", async () => {
    await uploadTwoLogs();
    const second = await screen.findByRole("region", { name: "b.log" });
    await waitFor(() => expect(toggle(second).disabled).toBe(false));
    let finish: (value: never) => void = () => {};
    vi.mocked(applyRedactionsCmd).mockReturnValueOnce(new Promise((r) => (finish = r)));
    fireEvent.click(toggle(second));
    expect(toggle(second).disabled).toBe(true);
    expect(continueButton().disabled).toBe(true);
    finish({} as never);
    await waitFor(() => expect(toggle(second).disabled).toBe(false));
  });

  it("lists the logs already on the issue and can check them again", async () => {
    vi.mocked(getIssueCmd).mockResolvedValueOnce({
      log_files: [{ id: "old.log", file_name: "old.log", file_size: 5, redacted: true }],
    } as never);
    page();
    await screen.findByText("old.log");
    await waitFor(() => expect(continueButton().disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: /check again/i }));
    await screen.findByRole("region", { name: "old.log" });
    expect(applyRedactionsCmd).toHaveBeenCalledWith("old.log", ["old.log-1"]);
  });

  it("waits for a re-check to finish before continuing or changing switches", async () => {
    await uploadTwoLogs();
    const second = await screen.findByRole("region", { name: "b.log" });
    await waitFor(() => expect(toggle(second).disabled).toBe(false));
    vi.mocked(detectPiiCmd).mockReturnValue(new Promise(() => {}));
    fireEvent.click(screen.getByRole("button", { name: /check again/i }));
    expect(continueButton().disabled).toBe(true);
    expect(toggle(second).disabled).toBe(true);
  });
});
