/** The list of steps and what is known about the file (docs/specs/streaming.md §19). */
import { useState, type ReactNode } from "react";
import {
  formatBytes,
  formatCount,
  formatDuration,
  formatMs,
  NO_VALUE,
  plural,
} from "../../lib/format";
import { audioLabel, videoFamily } from "./codec";
import { containerName, packingText, stepsOf, stuckNote, type Browser, type Step } from "./steps";
import type { StreamInfo } from "./stream";
import s from "./Watch.module.css";

const MARK = { done: "✓", now: "…", next: "·", failed: "✕" } as const;

function StepRow({ step }: { step: Step }) {
  return (
    <li aria-current={step.state === "now" ? "step" : undefined} data-state={step.state}>
      <span aria-hidden="true">{MARK[step.state]}</span>
      <span>
        {step.label}
        {step.detail && <span className={s.stepDetail}>{step.detail}</span>}
      </span>
      {step.ms !== null && <span className={s.stepTime}>{formatMs(step.ms)}</span>}
    </li>
  );
}

export function StreamSteps({
  info,
  library,
  browser,
}: {
  info: StreamInfo;
  library: boolean;
  browser: Browser;
}) {
  const note = stuckNote(info, browser.canPlay);
  return (
    <>
      <ol className={s.phases} aria-label="Getting the stream ready">
        {stepsOf(info, { library, browser }).map((step) => (
          <StepRow key={step.key} step={step} />
        ))}
      </ol>
      {note && (
        <p role="status" className={s.banner}>
          {note}
        </p>
      )}
    </>
  );
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <>
      <dt>{label}</dt>
      <dd>{children}</dd>
    </>
  );
}

/** Everything known about the stream so far: it fills up as the steps finish. */
export function StreamDetails({ info }: { info: StreamInfo }) {
  // Open on a wide screen. On a phone its twenty lines would push the page's controls a screen
  // down, so it starts folded there; after that the viewer's own toggling stands.
  const [open] = useState(() => !window.matchMedia("(max-width: 767px)").matches);
  const p = info.progress;
  const r = info.ready;
  if (!p.nzb && !p.file && p.providers.length === 0) return null;
  const gaps = r ? r.missing_articles + r.unavailable_articles : 0;
  // The file's own tracks: one the server converted lists under the track it came from.
  const sources = r?.audio.filter((a) => a.converted_from == null) ?? [];
  return (
    <details className={s.panel} open={open}>
      <summary>About this stream</summary>
      <dl className={s.facts}>
        {info.file_name && <Fact label="File">{info.file_name}</Fact>}
        {p.file && (
          <>
            <Fact label="Format">{containerName(p.file.container)}</Fact>
            <Fact label="Posted as">{packingText(p.file)}</Fact>
            <Fact label="Size">{formatBytes(p.file.size)}</Fact>
          </>
        )}
        {p.nzb && (
          <Fact label="NZB">
            {plural(p.nzb.files, "file")}, {plural(p.nzb.articles, "article")}
          </Fact>
        )}
        {r && (
          <>
            <Fact label="Video">
              {videoFamily(r.video_codec).name} ({r.video_codec}), {r.width}×{r.height}
              {r.frame_rate ? `, ${r.frame_rate.toFixed(2)} fps` : ""}, {r.video_range}
            </Fact>
            <Fact label="Sent">
              {r.video_converted ? "Converted to H.264 on the server" : "As it is, not converted"}
            </Fact>
            <Fact label="Length">{formatDuration(r.duration_ms / 1000)}</Fact>
            <Fact label="Bitrate">{(r.health.bitrate_mbps * 8).toFixed(1)} Mbit/s on average</Fact>
            <Fact label="Audio">
              {sources.length === 0
                ? "None"
                : sources.map((a) => (
                    <span key={a.index} className={s.factLine}>
                      {audioLabel(a)}
                      {a.sample_rate > 0 && ` · ${(a.sample_rate / 1000).toFixed(1)} kHz`}
                    </span>
                  ))}
            </Fact>
            <Fact label="Subtitles">
              {r.subtitles.length === 0
                ? "None"
                : r.subtitles.map((t) => (
                    <span key={t.index} className={s.factLine}>
                      {[t.name, t.language.toUpperCase(), t.forced && "forced"]
                        .filter(Boolean)
                        .join(" · ")}
                    </span>
                  ))}
            </Fact>
            <Fact label="Segments">
              {formatCount(r.segments)} in the video, {formatCount(p.segments_built)} built so far
              {p.segments_failed > 0 && `, ${formatCount(p.segments_failed)} failed`}
              {p.last_build_ms > 0 && `, the last in ${formatMs(p.last_build_ms)}`}
            </Fact>
          </>
        )}
        {p.bytes_read > 0 && <Fact label="Read so far">{formatBytes(p.bytes_read)}</Fact>}
        {p.checked && (
          <Fact label="Download speed">
            {p.checked.mbps > 0 ? `${p.checked.mbps.toFixed(1)} MB/s` : NO_VALUE}
          </Fact>
        )}
        {gaps > 0 && r && (
          <Fact label="Gaps">
            {plural(gaps, "article")}, {formatBytes(r.gap_bytes)} skipped
          </Fact>
        )}
        {p.providers.map((v) => (
          <Fact key={v.name} label={`Provider ${v.name}`}>
            {v.in_use} of {v.max_connections} connections in use
            {v.breaker === "open" && ", not answering"}
            {v.breaker === "half_open" && ", trying again"}
            {v.hold_ms != null && ", new connections on hold (it asked to try later)"}
            {v.dials_failed > 0 && `, ${formatCount(v.dials_failed)} failed connections`}
          </Fact>
        ))}
      </dl>
    </details>
  );
}
