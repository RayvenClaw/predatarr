/**
 * What the instance's hunt leaves alone besides single items: release groups left out after an
 * upgrade loop, and whole series ignored (SPEC §4.5). A series with no episode yet shows nowhere
 * else, so this is where it is undone.
 */
import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, unwrap, type Schemas } from "../../api/client";
import { keys, type Instance } from "../../api/queries";
import { Button, Card, ErrorText, Loading, RelTime, cx, ui } from "../../components/ui";
import { formatCount, inSentence, plural } from "../../lib/format";
import { refreshItemViews } from "../findings/actions";
import s from "./Instances.module.css";

type Block = Schemas["GroupBlockOut"];
type SeriesIgnore = Schemas["SeriesIgnoreOut"];

function BlockRow({ block, instanceId }: { block: Block; instanceId: number }) {
  const qc = useQueryClient();
  const lift = useMutation({
    mutationFn: () =>
      unwrap(api.DELETE("/api/v1/group-blocks/{id}", { params: { path: { id: block.id } } })),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: keys.groupBlocks(instanceId) });
      void qc.invalidateQueries({ queryKey: ["item"] });
    },
  });
  const title = block.title ?? `${block.kind === "movie" ? "Movie" : "Series"} ${block.arr_id}`;
  return (
    <li className={s.holdRow}>
      <span>
        <strong>{block.release_group}</strong> for {title}: left out after{" "}
        {plural(block.imports, "import")}, until <RelTime at={block.expires_at} upcoming />.
      </span>
      <Button
        size="sm"
        aria-label={`Allow again: ${block.release_group} for ${title}`}
        busy={lift.isPending}
        onClick={() => lift.mutate()}
      >
        Allow again
      </Button>
      <ErrorText error={lift.error} />
    </li>
  );
}

/** Blocks a page: the server cuts the list, so a long one costs no more than a short one. */
const BLOCKS_PER_PAGE = 5;

export function GroupBlocksCard({ inst }: { inst: Instance }) {
  const [offset, setOffset] = useState(0);
  const blocks = useQuery({
    queryKey: [...keys.groupBlocks(inst.id), offset],
    // The answer keeps the offset it was asked with: while the next page loads, the page before
    // still shows, and the range has to name the rows on screen.
    queryFn: async ({ signal }) => ({
      ...(await unwrap(
        api.GET("/api/v1/instances/{id}/group-blocks", {
          params: { path: { id: inst.id }, query: { limit: BLOCKS_PER_PAGE, offset } },
          signal,
        }),
      )),
      offset,
    }),
    // The page before stays while the next one loads, so the card keeps its height.
    placeholderData: keepPreviousData,
  });
  const d = blocks.data;
  const total = d?.total ?? 0;
  // The last block of the last page was lifted, or ended: step back to the page that is last now.
  const lastOffset = Math.max(0, Math.ceil(total / BLOCKS_PER_PAGE) - 1) * BLOCKS_PER_PAGE;
  if (d && offset > lastOffset) setOffset(lastOffset);
  return (
    <Card aria-label="Blocked groups">
      <h2 className={ui.cardTitle}>Blocked groups</h2>
      <div className={s.stack}>
        {blocks.isPending && <Loading />}
        {d && total === 0 && (
          <p className={ui.hint}>
            No release group is left out. One is when its grabs keep importing without fixing the
            item.
          </p>
        )}
        {d && d.items.length > 0 && (
          <ul className={cx(ui.list, ui.divided)} aria-label="Blocked release groups">
            {d.items.map((b) => (
              <BlockRow key={b.id} block={b} instanceId={inst.id} />
            ))}
          </ul>
        )}
        {d && total > BLOCKS_PER_PAGE && (
          <nav className={s.holdPager} aria-label="Pages of blocked groups">
            <span aria-live="polite">
              {formatCount(d.offset + 1)}–{formatCount(d.offset + d.items.length)} of{" "}
              {formatCount(total)}
            </span>
            <Button
              size="sm"
              disabled={offset === 0}
              onClick={() => setOffset(Math.max(0, offset - BLOCKS_PER_PAGE))}
            >
              Previous
            </Button>
            <Button
              size="sm"
              disabled={offset >= lastOffset}
              onClick={() => setOffset(offset + BLOCKS_PER_PAGE)}
            >
              Next
            </Button>
          </nav>
        )}
        <ErrorText error={blocks.error} />
      </div>
    </Card>
  );
}

function IgnoreRow({ ignore }: { ignore: SeriesIgnore }) {
  const qc = useQueryClient();
  const undo = useMutation({
    mutationFn: () =>
      unwrap(
        api.DELETE("/api/v1/instances/{id}/series/{series}/ignore", {
          params: { path: { id: ignore.instance_id, series: ignore.series_arr_id } },
        }),
      ),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: keys.seriesIgnores });
      refreshItemViews(qc);
    },
  });
  const title = ignore.title ?? `Series ${ignore.series_arr_id}`;
  return (
    <li className={s.holdRow}>
      <span>
        <strong>{title}</strong>: {plural(ignore.episodes, "episode")} now, later ones too,{" "}
        {ignore.until ? (
          <>
            until <RelTime at={ignore.until} upcoming />
          </>
        ) : (
          "for good"
        )}
        {ignore.reason ? ` · ${inSentence(ignore.reason)}` : ""}.
      </span>
      <Button
        size="sm"
        aria-label={`Unignore ${title}`}
        busy={undo.isPending}
        onClick={() => undo.mutate()}
      >
        Unignore
      </Button>
      <ErrorText error={undo.error} />
    </li>
  );
}

export function SeriesIgnoresCard({ inst }: { inst: Instance }) {
  const ignores = useQuery({
    queryKey: keys.seriesIgnores,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/series-ignores", { signal })),
  });
  const mine = ignores.data?.filter((i) => i.instance_id === inst.id);
  return (
    <Card aria-label="Ignored series">
      <h2 className={ui.cardTitle}>Ignored series</h2>
      <div className={s.stack}>
        {ignores.isPending && <Loading />}
        {mine && mine.length === 0 && (
          <p className={ui.hint}>
            No series is ignored. Ignore one from an episode's details on Findings.
          </p>
        )}
        {mine && mine.length > 0 && (
          <ul className={cx(ui.list, ui.divided)} aria-label="Ignored series">
            {mine.map((i) => (
              <IgnoreRow key={i.series_arr_id} ignore={i} />
            ))}
          </ul>
        )}
        <ErrorText error={ignores.error} />
      </div>
    </Card>
  );
}
