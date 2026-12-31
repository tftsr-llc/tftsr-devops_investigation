import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import NewIssue from "@/pages/NewIssue";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn().mockResolvedValue([]) }));

describe("New Issue domain cards", () => {
  it("shows the Forensic card with its own icon", () => {
    render(
      <MemoryRouter>
        <NewIssue />
      </MemoryRouter>,
    );
    const card = screen.getByText("Forensic").parentElement!;
    expect(card.querySelector("svg[class*='lucide-fingerprint']")).not.toBeNull();
  });
});
