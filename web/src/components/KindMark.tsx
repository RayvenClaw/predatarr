import s from "./KindMark.module.css";

const BOOK = "M12 6c-2-1.5-5-2-9-2v14c4 0 7 .5 9 2 2-1.5 5-2 9-2V4c-4 0-7 .5-9 2zM12 6v14";
const CAMERA = "M3 7h12v10H3zM15 11l6-3v8l-6-3";

const ICON: Record<string, string> = {
  // A film frame and a TV screen, in a 24×24 box.
  radarr: "M5 4h14v16H5zM5 8h2M5 12h2M5 16h2M17 8h2M17 12h2M17 16h2",
  sonarr: "M4 6h16v11H4zM9 21h6M12 17v4",
  // A note, an open book and a camera.
  lidarr: "M9 18V5l11-2v13M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0M20 16a3 3 0 1 1-6 0 3 3 0 0 1 6 0",
  readarr: BOOK,
  chaptarr: BOOK,
  whisparr: CAMERA,
  whisparr_v3: CAMERA,
};

/** Which *arr an instance is, at a glance: a tile in its app's colour. The name says it too. */
export function KindMark({ kind }: { kind: string }) {
  return (
    <span className={s.mark} data-kind={kind} aria-hidden="true">
      <svg
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
        strokeLinejoin="round"
      >
        <path d={ICON[kind] ?? ICON.radarr} />
      </svg>
    </span>
  );
}
