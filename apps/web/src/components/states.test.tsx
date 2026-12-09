import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { EmptyState, ErrorState, StatusBadgeTone } from "./states";
import { ApiError } from "@/lib/api";

describe("states", () => {
  it("renders API error messages and hides unexpected errors", () => {
    const { unmount } = render(<ErrorState error={new ApiError(400, "bad_request", "Name is required.")} />);
    expect(screen.getByRole("alert")).toHaveTextContent("Name is required.");
    unmount();
    render(<ErrorState error={new Error("stack trace secret")} />);
    expect(screen.getByRole("alert")).not.toHaveTextContent("stack trace secret");
  });
  it("renders empty states", () => {
    render(<EmptyState title="No calls yet" />);
    expect(screen.getByText("No calls yet")).toBeInTheDocument();
  });
  it("maps statuses to tones", () => {
    expect(StatusBadgeTone("completed")).toBe("success");
    expect(StatusBadgeTone("failed")).toBe("danger");
  });
});
