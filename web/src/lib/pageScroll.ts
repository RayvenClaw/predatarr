import {
  observeWindowOffset,
  observeWindowRect,
  windowScroll,
  type VirtualizerOptions,
} from "@tanstack/react-virtual";
import { useLayoutEffect, useState, type RefObject } from "react";

/**
 * Makes `useVirtualizer` follow the window instead of a scrolling box, as `useWindowVirtualizer`
 * does: for a list that is a box on a wide screen and part of the page on a phone. The library
 * types its hook for one or the other, never both.
 */
export const pageScroll = {
  getScrollElement: () => window,
  observeElementRect: observeWindowRect,
  observeElementOffset: observeWindowOffset,
  scrollToFn: windowScroll,
} as unknown as Pick<
  VirtualizerOptions<HTMLDivElement, Element>,
  "getScrollElement" | "observeElementRect" | "observeElementOffset" | "scrollToFn"
>;

/** What the phone's bars cover at either end of the window: a row scrolled to stops clear of it. */
export const PAGE_BARS = 64;

/**
 * How far down the page `ref` starts, kept current while what stands above it changes height
 * (filters, a banner, the help panel). 0 while `on` is false.
 */
export function usePageTop(ref: RefObject<HTMLElement | null>, on: boolean): number {
  const [top, setTop] = useState(0);
  useLayoutEffect(() => {
    const el = ref.current;
    const main = document.getElementById("main") ?? document.body;
    if (!on || !el) return;
    const measure = () => setTop(Math.round(el.getBoundingClientRect().top + window.scrollY));
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(main);
    return () => observer.disconnect();
  }, [ref, on]);
  return on ? top : 0;
}
