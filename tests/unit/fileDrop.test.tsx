import { describe, it, expect, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import LogUpload from "@/pages/LogUpload";
import { onFileDrop } from "@/lib/fileDrop";
import { onFileDrop as onFileDropWeb } from "@/web/fileDrop";
import { uploadLogFileCmd, uploadImageAttachmentCmd } from "@/lib/tauriCommands";
import { storeFile } from "@/lib/storeFile";

type Drop = { payload: { type: string; paths?: string[] } };
let emit: (event: Drop) => void;
const unlisten = vi.fn();

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: vi.fn(() => ({
    onDragDropEvent: vi.fn(async (handler: (event: Drop) => void) => {
      emit = handler;
      return unlisten;
    }),
  })),
}));
vi.mock("@/lib/storeFile", () => ({ storeFile: vi.fn() }));
vi.mock("@/lib/tauriCommands", () => ({
  uploadLogFileCmd: vi.fn(async () => ({ id: "f1", file_name: "a.log", file_size: 2048 })),
  uploadImageAttachmentCmd: vi.fn(async () => ({ id: "g1", file_name: "s.png", file_size: 1 })),
  uploadPasteImageCmd: vi.fn(),
  listImageAttachmentsCmd: vi.fn(async () => []),
  deleteImageAttachmentCmd: vi.fn(),
  getImageAttachmentDataCmd: vi.fn(async () => ""),
  getIssueCmd: vi.fn(async () => ({ log_files: [] })),
  deleteLogFileCmd: vi.fn(),
  detectPiiCmd: vi.fn(),
  applyRedactionsCmd: vi.fn(),
}));

const drop = (...paths: string[]) => act(async () => emit({ payload: { type: "drop", paths } }));

describe("dropping files on the desktop app", () => {
  it("reports only drops, with their paths", async () => {
    const handler = vi.fn();
    await onFileDrop(handler);
    emit({ payload: { type: "over" } });
    emit({ payload: { type: "drop", paths: ["/tmp/a.log"] } });
    expect(handler.mock.calls).toEqual([[["/tmp/a.log"]]]);
    expect(getCurrentWebview).toHaveBeenCalled();
  });

  it("does nothing in the web edition, where the page receives drops itself", async () => {
    const handler = vi.fn();
    (await onFileDropWeb(handler))();
    expect(handler).not.toHaveBeenCalled();
  });

  it("lists dropped logs for upload and uploads dropped images at once", async () => {
    const view = render(
      <MemoryRouter initialEntries={["/issue/i1/logs"]}>
        <Routes>
          <Route path="/issue/:id/logs" element={<LogUpload />} />
        </Routes>
      </MemoryRouter>
    );
    await act(async () => {});
    await drop("/var/log/a.log", "C:\\shots\\s.PNG");
    await waitFor(() =>
      expect(uploadImageAttachmentCmd).toHaveBeenCalledWith("i1", "C:\\shots\\s.PNG")
    );
    expect(screen.getByText("a.log")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /upload files/i }));
    await waitFor(() => expect(uploadLogFileCmd).toHaveBeenCalledWith("i1", "/var/log/a.log"));
    await screen.findByText("(2.0 KB)");
    expect(storeFile).not.toHaveBeenCalled();
    view.unmount();
    expect(unlisten).toHaveBeenCalled();
  });
});
