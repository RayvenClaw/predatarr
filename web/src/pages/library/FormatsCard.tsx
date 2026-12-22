/** How many files use each video codec, HDR type, resolution, audio codec and container. */
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap } from "../../api/client";
import { ErrorState, Select, Skeleton, ui } from "../../components/ui";
import { formatCount, plural } from "../../lib/format";
import { libraryKeys } from "./queries";
import s from "./Library.module.css";

const DIMENSIONS = [
  ["video_codec", "Video codec"],
  ["hdr", "HDR"],
  ["resolution", "Resolution"],
  ["audio_codec", "Audio codec"],
  ["container", "Container"],
] as const;

export function FormatsCard() {
  const [open, setOpen] = useState(false);
  const [instance, setInstance] = useState<number | null>(null);
  // Only asked once opened; the key is in the library family, so library events refresh it.
  const formats = useQuery({
    queryKey: [...libraryKeys.all, "formats"],
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/library/formats", { signal })),
    enabled: open,
    staleTime: 60_000,
  });
  const data = formats.data;
  // An instance deleted since it was chosen falls back to all of them, not to an empty card.
  const one =
    instance === null ? undefined : data?.instances.find((i) => i.instance_id === instance);
  const chosen = one ? instance : null;
  const shown = one ?? data?.total;

  return (
    <details className={s.formats} onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>File formats</summary>
      {open && formats.isError && (
        <ErrorState stale error={formats.error} onRetry={() => void formats.refetch()} />
      )}
      {open && !data && !formats.isError && <Skeleton height="6rem" />}
      {data && shown && (
        <>
          <div className={ui.actions}>
            {data.instances.length > 1 && (
              <label className={ui.inline}>
                <span>Instance</span>
                <Select
                  value={chosen ?? ""}
                  onChange={(e) => setInstance(e.target.value ? Number(e.target.value) : null)}
                >
                  <option value="">All instances</option>
                  {data.instances.map((i) => (
                    <option key={i.instance_id} value={i.instance_id ?? ""}>
                      {i.instance_name}
                    </option>
                  ))}
                </Select>
              </label>
            )}
            <span className={ui.muted}>
              {plural(shown.files, "file")} with media info or a name.
            </span>
          </div>
          <div className={s.formatGrid}>
            {DIMENSIONS.map(([key, title]) => (
              <section key={key} aria-label={title}>
                <h2 className={ui.eyebrow}>{title}</h2>
                <ul className={s.formatList}>
                  {shown[key].map((c) => (
                    <li key={c.value}>
                      <span>{c.value}</span>
                      <span className={s.formatBar} aria-hidden="true">
                        <span
                          style={{ width: `${Math.max(2, (100 * c.count) / (shown.files || 1))}%` }}
                        />
                      </span>
                      <span className={ui.num}>{formatCount(c.count)}</span>
                    </li>
                  ))}
                </ul>
              </section>
            ))}
          </div>
        </>
      )}
    </details>
  );
}
