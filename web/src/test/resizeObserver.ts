import { act } from "@testing-library/react";
import { vi } from "vitest";

/** One ResizeObserver the code under test made: what it watches, and a way to report a size. */
export interface Observed {
  report: (blockSize: number) => void;
  targets: Element[];
  disconnected: boolean;
}

/** Stands in for the browser's ResizeObserver: the test reports the sizes itself. */
export function stubResizeObserver() {
  const observed: Observed[] = [];
  vi.stubGlobal(
    "ResizeObserver",
    class {
      o: Observed;
      constructor(callback: ResizeObserverCallback) {
        this.o = {
          report: (blockSize) =>
            act(() =>
              callback(
                [
                  {
                    borderBoxSize: [{ blockSize, inlineSize: 320 }],
                  } as unknown as ResizeObserverEntry,
                ],
                this as unknown as ResizeObserver,
              ),
            ),
          targets: [],
          disconnected: false,
        };
        observed.push(this.o);
      }
      observe(target: Element) {
        this.o.targets.push(target);
      }
      unobserve() {}
      disconnect() {
        this.o.disconnected = true;
      }
    },
  );
  return observed;
}

/** The observers still watching `el`. */
export const watching = (observed: Observed[], el: Element) =>
  observed.filter((o) => !o.disconnected && o.targets.includes(el));
