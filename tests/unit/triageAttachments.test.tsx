import { describe, it, expect, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { open } from "@tauri-apps/plugin-dialog";
import Triage from "@/pages/Triage";
import {
  chatMessageCmd,
  uploadLogFileCmd,
  uploadImageAttachmentCmd,
  getIssueCmd,
  getIssueMessagesCmd,
  listImageAttachmentsCmd,
  updateIssueCmd,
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
  listImageAttachmentsCmd: vi.fn(async () => []),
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

  it("asks for a review when a screenshot is sent on its own", async () => {
    vi.mocked(open).mockResolvedValue(["/tmp/s.png"]);
    vi.mocked(uploadImageAttachmentCmd).mockResolvedValue({ id: "g1", file_name: "s.png" } as never);
    vi.mocked(chatMessageCmd).mockResolvedValue({ content: "seen" } as never);
    await open_triage();
    fireEvent.click(attachButton());
    await screen.findByText("s.png");
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    await waitFor(() => expect(chatMessageCmd).toHaveBeenCalled());
    expect(vi.mocked(chatMessageCmd).mock.calls[0][1]).toBe("Please review the attached files.");
  });

  const added = (id: string, name: string, uploaded_at: string) => ({
    id,
    file_name: name,
    uploaded_at,
  });
  const issueWith = (logs: unknown[]) =>
    ({
      issue: { id: "i1", title: "t", category: "linux", status: "open" },
      resolution_steps: [],
      log_files: logs,
    }) as never;

  it("can send a screenshot added on Log Upload without typing", async () => {
    vi.mocked(getIssueCmd).mockResolvedValueOnce(
      issueWith([added("f1", "a.log", "2026-01-01 10:00:00")])
    );
    vi.mocked(listImageAttachmentsCmd).mockResolvedValueOnce([
      added("g1", "s.png", "2026-01-01 10:00:00"),
    ] as never);
    vi.mocked(chatMessageCmd).mockResolvedValue({ content: "seen" } as never);
    await open_triage();
    await screen.findByText("s.png");
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    await waitFor(() => expect(chatMessageCmd).toHaveBeenCalled());
    expect(vi.mocked(chatMessageCmd).mock.calls[0][2]).toEqual(["f1"]);
  });

  it("does not offer again what an earlier message already sent", async () => {
    vi.mocked(getIssueCmd).mockResolvedValueOnce(
      issueWith([added("f1", "old.log", "2026-01-01 10:00:00")])
    );
    vi.mocked(getIssueMessagesCmd).mockResolvedValueOnce([
      { role: "user", content: "hi", created_at: "2026-01-01 11:00:00" },
    ] as never);
    vi.mocked(listImageAttachmentsCmd).mockResolvedValueOnce([
      added("g2", "new.png", "2026-01-01 12:00:00"),
    ] as never);
    await open_triage();
    await screen.findByText("new.png");
    expect(screen.queryByText("old.log")).toBeNull();
  });

  it("still closes the issue when the only unsent files came from Log Upload", async () => {
    vi.mocked(listImageAttachmentsCmd).mockResolvedValueOnce([
      added("g1", "s.png", "2026-01-01 10:00:00"),
    ] as never);
    await open_triage();
    await screen.findByText("s.png");
    const box = screen.getByRole("textbox");
    fireEvent.change(box, { target: { value: "please close this issue" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() =>
      expect(updateIssueCmd).toHaveBeenCalledWith("i1", { status: "resolved" })
    );
    expect(chatMessageCmd).not.toHaveBeenCalled();
  });
});
