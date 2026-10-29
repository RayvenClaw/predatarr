import { act, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useClock } from "./clock";

const setHidden = (hidden: boolean) =>
  Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });

// Back to jsdom's own.
afterEach(() => void Reflect.deleteProperty(document, "hidden"));

describe("useClock", () => {
  it("renews the time every 30 s while shown, and at once when shown again", () => {
    vi.useFakeTimers();
    let seen = 0;
    let renders = 0;
    function Clock() {
      seen = useClock();
      renders++;
      return null;
    }
    const { unmount } = render(<Clock />);
    const start = seen;
    act(() => void vi.advanceTimersByTime(30_000));
    expect(seen).toBe(start + 30_000);

    // A hidden tab is not re-rendered for a clock nobody sees.
    setHidden(true);
    const before = renders;
    act(() => void vi.advanceTimersByTime(90_000));
    expect(seen).toBe(start + 30_000);
    expect(renders).toBe(before);

    setHidden(false);
    act(() => void document.dispatchEvent(new Event("visibilitychange")));
    expect(seen).toBe(start + 120_000);

    // With no reader left the clock stops, and a new one starts from the real time.
    unmount();
    expect(vi.getTimerCount()).toBe(0);
    vi.advanceTimersByTime(60_000);
    render(<Clock />);
    expect(seen).toBe(start + 180_000);
  });
});
