import { useEffect, useState } from "react";

/**
 * The time in ms, renewed every `ms` while the tab is shown and at once when it is shown again.
 * A component that calls it re-renders on that clock, so the relative times below it ("next
 * cycle in 3 minutes") move on while the data they are told from stays the same.
 */
export function useNow(ms: number): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const tick = () => {
      if (!document.hidden) setNow(Date.now());
    };
    const timer = setInterval(tick, ms);
    document.addEventListener("visibilitychange", tick);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", tick);
    };
  }, [ms]);
  return now;
}
