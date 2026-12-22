/** A stream's progress for the tests of the watch page. */
import type { StreamInfo } from "./stream";

type Progress = StreamInfo["progress"];

export function progress(over: Partial<Progress> = {}): Progress {
  return {
    elapsed_ms: 1_000,
    timeline: [],
    work: null,
    quiet_ms: 0,
    bytes_read: 0,
    nzb: null,
    file: null,
    checked: null,
    segments_built: 0,
    segments_failed: 0,
    segments_building: 0,
    last_build_ms: 0,
    providers: [],
    on_disk: "none",
    articles_in_flight: 0,
    remembered: false,
    ...over,
  };
}
