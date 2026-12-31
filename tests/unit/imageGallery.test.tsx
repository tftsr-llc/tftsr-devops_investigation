import { describe, it, expect, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import ImageGallery from "@/components/ImageGallery";
import { getImageAttachmentDataCmd } from "@/lib/tauriCommands";

vi.mock("@/lib/tauriCommands", () => ({
  getImageAttachmentDataCmd: vi.fn(async () => "data:image/png;base64,QUJD"),
}));

describe("image gallery", () => {
  it("shows an image as the backend describes it, using its stored data", async () => {
    // The fields exactly as the backend serialises them.
    const image = {
      id: "g1",
      issue_id: "i1",
      file_name: "shot.png",
      file_path: "/stored/shot.png",
      file_size: 3,
      mime_type: "image/png",
      upload_hash: "abc123",
      uploaded_at: "",
      pii_warning_acknowledged: true,
      is_paste: false,
    };
    render(<ImageGallery images={[image]} />);
    expect(getImageAttachmentDataCmd).toHaveBeenCalledWith("g1");
    await waitFor(() =>
      expect(screen.getByAltText("shot.png").getAttribute("src")).toBe("data:image/png;base64,QUJD")
    );
  });
});
