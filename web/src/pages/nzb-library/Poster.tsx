import { ImagePlus } from "lucide-react";
import { baseUrl } from "../../api/client";
import type { NzbEntry } from "./model";
import s from "./NzbLibrary.module.css";

export const posterUrl = (e: Pick<NzbEntry, "id" | "poster_version">) =>
  e.poster_version ? `${baseUrl()}/api/v1/nzb-library/${e.id}/poster?v=${e.poster_version}` : null;

/**
 * The picture of a row, cut to a poster's shape. Lazy: only the rows on screen fetch theirs, and a
 * version in the URL keeps each in the browser's cache for good.
 */
export function PosterThumb({ src }: { src: string | null }) {
  if (!src) {
    return (
      <span className={s.posterEmpty}>
        <ImagePlus size={18} aria-hidden="true" />
      </span>
    );
  }
  return (
    <img
      className={s.poster}
      src={src}
      alt=""
      width={48}
      height={72}
      loading="lazy"
      decoding="async"
      draggable={false}
    />
  );
}
