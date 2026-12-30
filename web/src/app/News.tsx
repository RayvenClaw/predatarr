import { CircleArrowUp } from "lucide-react";
import { lazy, Suspense, useState } from "react";
import { useLocation } from "react-router";
import { Button } from "../components/ui";
import { useUpdates } from "./updates";
import s from "./Shell.module.css";

// Seen once per version: its code and the notes load when it opens.
const WhatsNew = lazy(() =>
  import("../pages/updates/WhatsNew").then((m) => ({ default: m.WhatsNew })),
);

/** The "What's new" window while `open`. */
export function NewsWindow({
  open,
  updated,
  onClose,
}: {
  open: boolean;
  /** It opened by itself after an update. */
  updated?: boolean;
  onClose: () => void;
}) {
  if (!open) return null;
  return (
    <Suspense fallback={null}>
      <WhatsNew updated={updated} onClose={onClose} />
    </Suspense>
  );
}

/** Beside the brand, only while a newer version is out: opens what it brings. */
export function UpdateButton() {
  const updates = useUpdates();
  const [open, setOpen] = useState(false);
  const version = updates.data?.available;
  return (
    <>
      {version && (
        <Button
          variant="ghost"
          size="sm"
          icon
          className={s.update}
          aria-label={`Version ${version} is available. See what is new.`}
          title={`Version ${version} is available`}
          onClick={() => setOpen(true)}
        >
          <CircleArrowUp size={16} aria-hidden="true" />
        </Button>
      )}
      <NewsWindow open={open} onClose={() => setOpen(false)} />
    </>
  );
}

/** Opens "What's new" by itself, once, after predatarr was updated; not over a video. */
export function UpdatedNotice() {
  const updates = useUpdates();
  const { pathname } = useLocation();
  // Open until it is closed: loading the news again must not take it away.
  const [state, setState] = useState<"waiting" | "open" | "done">("waiting");
  if (state === "waiting" && updates.data?.unseen && !pathname.startsWith("/watch/"))
    setState("open");
  return <NewsWindow open={state === "open"} updated onClose={() => setState("done")} />;
}
