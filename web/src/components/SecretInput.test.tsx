import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { SecretInput } from "./SecretInput";

describe("SecretInput", () => {
  it("masks the value until the button shows it, and masks it again", () => {
    render(<SecretInput aria-label="API key" defaultValue="abc123" />);
    const input = screen.getByLabelText("API key");
    expect(input).toHaveProperty("type", "password");

    fireEvent.click(screen.getByRole("button", { name: "Show the typed value" }));
    expect(input).toHaveProperty("type", "text");
    expect(
      screen.getByRole("button", { name: "Hide the typed value" }).getAttribute("aria-pressed"),
    ).toBe("true");

    fireEvent.click(screen.getByRole("button", { name: "Hide the typed value" }));
    expect(input).toHaveProperty("type", "password");
  });

  it("keeps the input's own props, and turns the button off with the field", () => {
    render(<SecretInput aria-label="Key" name="api_key" maxLength={8} disabled />);
    const input = screen.getByLabelText("Key");
    expect(input).toHaveProperty("name", "api_key");
    expect(input).toHaveProperty("maxLength", 8);
    expect(screen.getByRole("button")).toHaveProperty("disabled", true);
  });
});
