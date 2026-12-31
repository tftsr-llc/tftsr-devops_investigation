import { describe, it, expect, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { ChatWindow } from "@/components/ChatWindow";

const view = (pendingFiles: { name: string }[]) => {
  Element.prototype.scrollIntoView = vi.fn();
  const onSend = vi.fn();
  render(
    <ChatWindow messages={[]} onSend={onSend} isLoading={false} pendingFiles={pendingFiles as never} />
  );
  fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
  return onSend;
};

describe("sending only an attachment", () => {
  it("sends a screenshot with no typed text", () => {
    expect(view([{ name: "s.png" }])).toHaveBeenCalledWith("");
  });

  it("sends nothing when there is neither text nor a file", () => {
    expect(view([])).not.toHaveBeenCalled();
  });
});
