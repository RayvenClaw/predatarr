/** A picture of a release in a dialog, with the release's other pictures a step away. */
import { useEffect, useState } from "react";
import { Button, Modal } from "../../components/ui";
import { baseName, fileUrl, type Entry } from "./files";
import s from "./Files.module.css";

export function Picture({
  id,
  pictures,
  start,
  onClose,
}: {
  id: string;
  pictures: Entry[];
  start: number;
  onClose: () => void;
}) {
  const [at, setAt] = useState(
    Math.max(
      0,
      pictures.findIndex((p) => p.id === start),
    ),
  );
  const [failed, setFailed] = useState<number | null>(null);
  const last = pictures.length - 1;
  const now = pictures[at];
  const go = (to: number) => setAt(Math.min(last, Math.max(0, to)));
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "ArrowLeft") setAt((n) => Math.max(0, n - 1));
      if (e.key === "ArrowRight") setAt((n) => Math.min(last, n + 1));
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [last]);
  if (!now) return null;
  return (
    <Modal
      open
      wide
      onOpenChange={(open) => !open && onClose()}
      title={baseName(now.name)}
      description={pictures.length > 1 ? `Picture ${at + 1} of ${pictures.length}` : undefined}
      footer={
        <>
          <Button disabled={at === 0} onClick={() => go(at - 1)}>
            Previous
          </Button>
          <Button disabled={at === last} onClick={() => go(at + 1)}>
            Next
          </Button>
        </>
      }
    >
      {failed === now.id ? (
        <p role="alert" className={s.pictureMissing}>
          This picture could not be opened. It may be incomplete on your Usenet providers.
        </p>
      ) : (
        <img
          key={now.id}
          className={s.picture}
          src={fileUrl(id, now.id, "image")}
          alt={baseName(now.name)}
          onError={() => setFailed(now.id)}
        />
      )}
    </Modal>
  );
}
