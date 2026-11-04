/**
 * The button that plays an NZB of your own, and the page-wide drop for a file (spec streaming.md
 * §28). The dialog is its own chunk: it loads when the button is pressed or a file is dropped.
 */
import { lazy, Suspense, useEffect, useState } from "react";
import { Button } from "../../components/ui";
import { carriesFiles, isNzbName } from "./ownNzb";

const Dialog = lazy(() => import("./OwnNzbDialog"));

export function OwnNzbButton() {
  const [open, setOpen] = useState(false);
  const [dropped, setDropped] = useState<File | undefined>();
  useEffect(() => {
    // `dragover` must be cancelled for `drop` to fire; only files are taken, so a dragged entry of
    // the NZB library (which carries none) passes by.
    const over = (e: DragEvent) => {
      if (carriesFiles(e)) e.preventDefault();
    };
    const drop = (e: DragEvent) => {
      if (!carriesFiles(e)) return;
      e.preventDefault();
      const file = Array.from(e.dataTransfer?.files ?? []).find((f) => isNzbName(f.name));
      if (!file) return;
      setDropped(file);
      setOpen(true);
    };
    window.addEventListener("dragover", over);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragover", over);
      window.removeEventListener("drop", drop);
    };
  }, []);
  const close = () => {
    setOpen(false);
    setDropped(undefined);
  };
  return (
    <>
      <Button onClick={() => setOpen(true)}>Play your own NZB</Button>
      {open && (
        <Suspense fallback={null}>
          <Dialog dropped={dropped} onClose={close} />
        </Suspense>
      )}
    </>
  );
}
