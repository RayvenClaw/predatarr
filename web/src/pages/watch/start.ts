/**
 * What a click on Play sets going beside the stream itself (docs/specs/streaming.md §45), so that the
 * watch page has nothing left to fetch when the stream is ready. The pages with a Play button load this,
 * so it stays small; the watch page's side of it is in `stream.ts`.
 */
import type { QueryClient } from "@tanstack/react-query";
import type { Schemas } from "../../api/client";

// The player (Video.js, hls.js, the skin's styles: about 250 kB gzipped) is its own chunk, not
// prefetched with the pages (web/scripts/prefetch-pages.ts) because few visitors watch.
export const loadPlayer = () => import("./Player");

/** Requests the player's code while the server starts the stream. */
export const fetchPlayer = () => {
  // The watch page asks again and shows what went wrong; here a failure costs only the head start.
  loadPlayer().catch(() => {});
};

export const streamKey = (id: string) => ["stream", id] as const;

/** The answer to a start is the page's first look at the stream: it shows its steps at once. */
export const keepStarted = (client: QueryClient, stream: Schemas["StreamInfo"]) =>
  client.setQueryData(streamKey(stream.id), stream);
