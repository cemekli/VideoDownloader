import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Modal } from "./Modal";

// The keys every dialog shares (§9.4): Esc closes, Tab and Shift+Tab wrap
// and skip disabled controls. AddUrlDialog uses the same helper
// (REVIEW_ASTRA S5).
describe("Modal keys", () => {
  it("Tab and Shift+Tab wrap inside the dialog and skip disabled controls; Esc closes", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(
      <Modal title="T" onClose={onClose} testId="m">
        <input aria-label="first" />
        <button type="button" disabled>
          off
        </button>
        <input aria-label="disabled field" disabled />
        <button type="button">last</button>
      </Modal>,
    );
    const first = screen.getByLabelText("first");
    const last = screen.getByText("last");
    expect(first).toHaveFocus();
    await user.tab({ shift: true });
    expect(last).toHaveFocus();
    await user.tab();
    expect(first).toHaveFocus();
    await user.tab();
    expect(last).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
