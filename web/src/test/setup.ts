import { cleanup, configure } from "@testing-library/react";
import { afterEach, vi } from "vitest";

// Routes load lazily, and the first import of a page compiles everything it reaches: over 10 s on
// a CI runner that shares its cores with the Rust build. A passing query still returns as soon as
// it matches, so this only makes a real failure slow. Tests pass no timeouts of their own: this
// stays the one wait, below `testTimeout` in vite.config.ts.
configure({ asyncUtilTimeout: 60_000 });

if (typeof window !== "undefined") {
  // jsdom lacks the layout APIs that TanStack Virtual and the charts touch.
  class ResizeObserverStub {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  globalThis.ResizeObserver ??= ResizeObserverStub as unknown as typeof ResizeObserver;

  // Tests see a wide desktop with a mouse, where none of the app's queries (narrow, coarse, reduced
  // motion, installed) match; one about a phone stubs its own. jsdom's matchMedia answers for a
  // screen of 1024 x 768 that cannot be changed, on which the tables turn into cards.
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

  // TanStack Virtual sizes its viewport from clientWidth/clientHeight, which jsdom
  // reports as 0; give scroll containers (role=grid) a desktop-sized box.
  for (const [prop, size] of [
    ["clientHeight", 800],
    ["clientWidth", 1024],
  ] as const) {
    Object.defineProperty(HTMLElement.prototype, prop, {
      configurable: true,
      get(this: HTMLElement) {
        return this.getAttribute("role")?.endsWith("grid") ? size : 0;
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
