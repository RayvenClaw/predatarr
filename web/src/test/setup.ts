import { cleanup, configure } from "@testing-library/react";
import { afterEach, vi } from "vitest";

// Routes load lazily: on a busy machine the first import of a page's chunk can take longer than
// the default 1 s that findBy* waits. A passing query still returns as soon as it matches.
configure({ asyncUtilTimeout: 5_000 });

if (typeof window !== "undefined") {
  // jsdom lacks the layout APIs that TanStack Virtual and the charts touch.
  class ResizeObserverStub {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  globalThis.ResizeObserver ??= ResizeObserverStub as unknown as typeof ResizeObserver;

  if (!window.matchMedia) {
    window.matchMedia = (query: string) =>
      ({
        matches: false,
        media: query,
        onchange: null,
        addEventListener: () => {},
        removeEventListener: () => {},
        addListener: () => {},
        removeListener: () => {},
        dispatchEvent: () => false,
      }) as MediaQueryList;
  }

  // TanStack Virtual sizes its viewport from clientWidth/clientHeight, which jsdom
  // reports as 0; give scroll containers (role=grid) a desktop-sized box.
  for (const [prop, size] of [
    ["clientHeight", 800],
    ["clientWidth", 1024],
  ] as const) {
    Object.defineProperty(HTMLElement.prototype, prop, {
      configurable: true,
      get(this: HTMLElement) {
        return this.getAttribute("role") === "grid" ? size : 0;
      },
    });
  }

  // jsdom has no modal dialogs: showModal() and close() only toggle `open`.
  HTMLDialogElement.prototype.showModal ??= function showModal(this: HTMLDialogElement) {
    this.open = true;
  };
  HTMLDialogElement.prototype.close ??= function close(this: HTMLDialogElement) {
    this.open = false;
  };

  Element.prototype.scrollIntoView ??= function scrollIntoView() {};
  // jsdom's own only reports "not implemented"; a page change scrolls the window to the top.
  window.scrollTo = function scrollTo() {};
}

afterEach(() => {
  cleanup();
  // Folded help, a hidden guide or "show all settings" must not carry into the next test.
  globalThis.localStorage?.clear();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});
