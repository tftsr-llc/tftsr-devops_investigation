import { describe, it, expect, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import LogUpload from "@/pages/LogUpload";
import { uploadLogFileCmd, uploadImageAttachmentCmd, deleteLogFileCmd } from "@/lib/tauriCommands";
import { storeFile } from "@/lib/storeFile";

vi.mock("@/lib/storeFile", () => ({ storeFile: vi.fn(async (f: File) => `/stored/${f.name}`) }));
vi.mock("@/lib/fileDrop", () => ({ onFileDrop: vi.fn(async () => () => {}) }));
vi.mock("@/lib/tauriCommands", () => ({
  uploadLogFileCmd: vi.fn(async () => ({ id: "f1", file_name: "a.log" })),
  uploadImageAttachmentCmd: vi.fn(async () => ({ id: "g1", file_name: "s.png", file_size: 1 })),
  uploadPasteImageCmd: vi.fn(),
  listImageAttachmentsCmd: vi.fn(async () => []),
  deleteImageAttachmentCmd: vi.fn(),
  getImageAttachmentDataCmd: vi.fn(async () => ""),
  getIssueCmd: vi.fn(async () => ({ log_files: [] })),
  deleteLogFileCmd: vi.fn(async () => {}),
  detectPiiCmd: vi.fn(),
  applyRedactionsCmd: vi.fn(),
}));

const page = () =>
  render(
    <MemoryRouter initialEntries={["/issue/i1/logs"]}>
      <Routes>
        <Route path="/issue/:id/logs" element={<LogUpload />} />
      </Routes>
    </MemoryRouter>
  );

describe("Log Upload", () => {
  it("stores chosen files and images, then uploads them by their stored path", async () => {
    const { container } = page();
    const [logs, images] = Array.from(container.querySelectorAll('input[type="file"]'));
    fireEvent.change(logs, { target: { files: [new File(["x"], "a.log")] } });
    fireEvent.click(screen.getByRole("button", { name: /upload/i }));
    await waitFor(() => expect(uploadLogFileCmd).toHaveBeenCalledWith("i1", "/stored/a.log"));
    fireEvent.change(images, {
      target: { files: [new File(["x"], "s.png", { type: "image/png" })] },
    });
    await waitFor(() =>
      expect(uploadImageAttachmentCmd).toHaveBeenCalledWith("i1", "/stored/s.png")
    );
    expect(storeFile).toHaveBeenCalledTimes(2);
  });

  it("keeps track of the files that uploaded when another fails", async () => {
    vi.mocked(uploadLogFileCmd)
      .mockResolvedValueOnce({ id: "f1", file_name: "good.log" } as never)
      .mockRejectedValueOnce("File type '.xlsx' is not supported.");
    const { container } = page();
    const [logs] = Array.from(container.querySelectorAll('input[type="file"]'));
    fireEvent.change(logs, {
      target: { files: [new File(["x"], "good.log"), new File(["x"], "bad.xlsx")] },
    });
    fireEvent.click(screen.getByRole("button", { name: /upload/i }));
    await screen.findByText(/bad\.xlsx: /);
    // Removing the good one must delete it, so it is not sent.
    const row = screen.getByText("good.log").closest("div")!.parentElement!;
    fireEvent.click(row.querySelector("button")!);
    await waitFor(() => expect(deleteLogFileCmd).toHaveBeenCalledWith("f1"));
  });
});
