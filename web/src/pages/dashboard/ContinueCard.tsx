/**
 * "Continue watching" on the dashboard: the saved NZBs the viewer stopped part way through, the
 * same row as the library page (spec streaming.md §35). Loaded on its own, so the dashboard does
 * not carry the poster code, and absent when there is nothing to continue.
 */
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { api, unwrap } from "../../api/client";
import { Card, ui } from "../../components/ui";
import { PosterThumb, posterUrl } from "../nzb-library/Poster";
import s from "../nzb-library/NzbLibrary.module.css";
import { where } from "../nzb-library/progress";

export default function ContinueCard() {
  const q = useQuery({
    queryKey: ["watch-continue"],
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/watch/continue", { signal })),
    // A convenience: the dashboard works without it.
    retry: false,
  });
  if (!q.data || q.data.length === 0) return null;
  return (
    <Card aria-labelledby="continue-title">
      <h2 id="continue-title" className={ui.cardTitle}>
        Continue watching
      </h2>
      <ul className={s.shelfList}>
        {q.data.map((e) => (
          <li key={e.library_id}>
            <Link to={`/watch/library/${e.library_id}`} className={s.shelfItem}>
              <PosterThumb
                src={posterUrl({ id: e.library_id, poster_version: e.poster_version })}
              />
              <span className={s.shelfName}>{e.name}</span>
              <span className={s.where}>{where(e)}</span>
              {e.duration > 0 && (
                <progress
                  className={s.shelfBar}
                  max={e.duration}
                  value={Math.min(e.seconds, e.duration)}
                  aria-label="Watched so far"
                />
              )}
            </Link>
          </li>
        ))}
      </ul>
    </Card>
  );
}
