import { describe, it, expect, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { open } from "@tauri-apps/plugin-dialog";
import Triage from "@/pages/Triage";
import {
  chatMessageCmd,
  uploadLogFileCmd,
  uploadImageAttachmentCmd,
  deleteImageAttachmentCmd,
  deleteLogFileCmd,
} from "@/lib/tauriCommands";
import { useSettingsStore } from "@/stores/settingsStore";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("@/lib/tauriCommands", () => ({
  chatMessageCmd: vi.fn(),
  uploadLogFileCmd: vi.fn(),
  uploadImageAttachmentCmd: vi.fn(),
  deleteImageAttachmentCmd: vi.fn(async () => {}),
  deleteLogFileCmd: vi.fn(async () => {}),
  getIssueCmd: vi.fn(async () => ({
    issue: { id: "i1", title: "t", category: "linux", status: "open" },
    resolution_steps: [],
  })),
  getIssueMessagesCmd: vi.fn(async () => []),
  updateIssueCmd: vi.fn(),
  addFiveWhyCmd: vi.fn(),
  addTimelineEventCmd: vi.fn(),
}));

const open_triage = async () => {
  render(
    <MemoryRouter initialEntries={["/issue/i1/triage"]}>
      <Routes>
        <Route path="/issue/:id/triage" element={<Triage />} />
      </Routes>
    </MemoryRouter>
  );
  await screen.findByText(/5-Whys root cause/);
};

const attachButton = () => screen.getByTitle(/attach/i);

describe("attachments on Triage", () => {
  beforeEach(() => {
    Element.prototype.scrollIntoView = vi.fn();
    useSettingsStore.setState({
      ai_providers: [{ name: "p", model: "m", api_url: "", api_key: "" } as never],
      active_provider: "p",
    });
    vi.mocked(uploadLogFileCmd).mockReset();
    vi.mocked(chatMessageCmd).mockReset();
  });

  it("keeps the files attached when the message fails, so a retry includes them", async () => {
    vi.mocked(open).mockResolvedValue(["/tmp/a.log"]);
    vi.mocked(uploadLogFileCmd).mockResolvedValue({ id: "f1", file_name: "a.log" } as never);
    vi.mocked(chatMessageCmd).mockRejectedValue("Could not read part 2");
    await open_triage();
    fireEvent.click(attachButton());
    await screen.findByText("a.log");
    const box = screen.getByRole("textbox");
    fireEvent.change(box, { target: { value: "why?" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await screen.findByText(/Could not read part 2/);
    expect(screen.getByText("a.log")).toBeTruthy();
    fireEvent.change(box, { target: { value: "again" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(chatMessageCmd).toHaveBeenCalledTimes(2));
    expect(vi.mocked(chatMessageCmd).mock.calls[1][2]).toEqual(["f1"]);
  });

  it("attaches the remaining files and names the ones that failed", async () => {
    vi.mocked(open).mockResolvedValue(["/tmp/bad.log", "/tmp/good.log"]);
    vi.mocked(uploadLogFileCmd)
      .mockRejectedValueOnce("unreadable")
      .mockResolvedValueOnce({ id: "f2", file_name: "good.log" } as never);
    await open_triage();
    fireEvent.click(attachButton());
    await screen.findByText("good.log");
    expect(screen.getByText(/bad\.log/)).toBeTruthy();
  });

  it("uploads pictures as images and warns they cannot be redacted", async () => {
    vi.mocked(open).mockResolvedValue(["/tmp/shot.PNG"]);
    vi.mocked(uploadImageAttachmentCmd).mockResolvedValue({ id: "g1", file_name: "shot.PNG" } as never);
    await open_triage();
    fireEvent.click(attachButton());
    await screen.findByText("shot.PNG");
    expect(uploadLogFileCmd).not.toHaveBeenCalled();
    expect(screen.getByText(/cannot be redacted/i)).toBeTruthy();
  });

  it("deletes a file that is removed, so it is never sent", async () => {
    vi.mocked(open).mockResolvedValue(["/tmp/a.log", "/tmp/s.png"]);
    vi.mocked(uploadLogFileCmd).mockResolvedValue({ id: "f1", file_name: "a.log" } as never);
    vi.mocked(uploadImageAttachmentCmd).mockResolvedValue({ id: "g1", file_name: "s.png" } as never);
    await open_triage();
    fireEvent.click(attachButton());
    await screen.findByText("s.png");
    fireEvent.click(screen.getByText("a.log").querySelector("button")!);
    await waitFor(() => expect(deleteLogFileCmd).toHaveBeenCalledWith("f1"));
    fireEvent.click((await screen.findByText("s.png")).querySelector("button")!);
    await waitFor(() => expect(deleteImageAttachmentCmd).toHaveBeenCalledWith("g1"));
  });
});
