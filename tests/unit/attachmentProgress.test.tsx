import { describe, it, expect, vi, beforeEach } from "vitest";
import { act, render, screen } from "@testing-library/react";
import { listen } from "@tauri-apps/api/event";
import { AttachmentProgress } from "@/components/AttachmentProgress";

type Progress = { issue_id: string; done: number; total: number };
let emit: (payload: Progress) => void;
const unlisten = vi.fn();

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

describe("attachment reading progress", () => {
  beforeEach(() => {
    vi.mocked(listen).mockImplementation(async (_event, handler) => {
      emit = (payload) => handler({ payload } as never);
      return unlisten;
    });
    unlisten.mockClear();
  });

  it("shows how many parts have been read for this issue", async () => {
    render(<AttachmentProgress issueId="i1" active />);
    await act(async () => {});
    expect(listen).toHaveBeenCalledWith("chat:attachment-progress", expect.any(Function));
    act(() => emit({ issue_id: "i1", done: 3, total: 12 }));
    expect(screen.getByRole("status").textContent).toContain("3 of 12");
  });

  it("ignores other issues and shows nothing when no request is running", async () => {
    const view = render(<AttachmentProgress issueId="i1" active />);
    await act(async () => {});
    act(() => emit({ issue_id: "other", done: 1, total: 2 }));
    expect(screen.queryByRole("status")).toBeNull();
    act(() => emit({ issue_id: "i1", done: 1, total: 2 }));
    view.rerender(<AttachmentProgress issueId="i1" active={false} />);
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("stops listening when it is removed", async () => {
    const view = render(<AttachmentProgress issueId="i1" active />);
    await act(async () => {});
    view.unmount();
    expect(unlisten).toHaveBeenCalled();
  });
});
