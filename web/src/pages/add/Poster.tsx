import { useState } from "react";
import { posterUrl, type LookupTitle } from "./queries";
import s from "./Add.module.css";

/** A title's poster, or a plain box naming its kind when it has none or it does not load. */
export function Poster({ title }: { title: LookupTitle }) {
  const [failed, setFailed] = useState(false);
  if (!title.poster || failed) {
    return (
      <div className={s.noPoster} aria-hidden="true">
        {title.kind === "movie" ? "Movie" : "Series"}
      </div>
    );
  }
  return (
    <img
      className={s.poster}
      src={posterUrl(title.poster)}
      alt=""
      loading="lazy"
      onError={() => setFailed(true)}
    />
  );
}
