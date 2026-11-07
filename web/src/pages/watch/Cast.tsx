/**
 * Handing the film to another screen (docs/specs/streaming.md §27). A TV fetches the film itself
 * and has no session cookie, so the page asks for a link that carries its own credential (one
 * stream, twelve hours at most) and gives it to:
 * - a TV, through a second, hidden video element: Chrome's Remote Playback (Chromecast, Android TV)
 *   and Safari's AirPlay picker need a plain URL, and the player's own element plays from a
 *   MediaSource, which has none;
 * - a player app on Android (VLC and others, which can cast too), by an intent link;
 * - anything else, as a link to copy.
 * The link is asked for when the menu opens: a TV picker opens only on the click itself, and
 * waiting for the server first would lose that click.
 */
import { useMutation } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState } from "react";
import { api, unwrap } from "../../api/client";
import { command, playlistText, vlcLink } from "./players";
import { useDismiss } from "./useDismiss";
import s from "./Watch.module.css";

type Link = { url: string; http_url?: string | null; expires_at: number };

type AirPlayVideo = HTMLVideoElement & {
  webkitShowPlaybackTargetPicker?: () => void;
  webkitCurrentPlaybackTargetIsWireless?: boolean;
};

/** What this browser can do: hand the URL to a TV picker, or only open and copy it. */
export function castAbilities(): { remote: boolean; airplay: boolean; android: boolean } {
  if (typeof window === "undefined") return { remote: false, airplay: false, android: false };
  const proto = window.HTMLVideoElement?.prototype as AirPlayVideo | undefined;
  return {
    remote: !!proto && "remote" in proto,
    airplay: !!proto && "webkitShowPlaybackTargetPicker" in proto,
    android: /Android/i.test(navigator.userAgent),
  };
}

/** An Android intent that opens `url` in a video player app of the viewer's choice. */
export function intentFor(url: string): string | null {
  try {
    const u = new URL(url);
    const scheme = u.protocol.replace(/:$/, "");
    return `intent://${u.host}${u.pathname}${u.search}#Intent;scheme=${scheme};type=application/vnd.apple.mpegurl;end`;
  } catch {
    return null;
  }
}

export function CastMenu({
  id,
  audio,
  at,
  visible,
  onRemote,
  onOpenChange,
}: {
  id: string;
  audio: number | null;
  /** The playing time, seconds: where the TV starts. */
  at: number;
  visible: boolean;
  /** The film went to another screen (true) or came back (false). */
  onRemote: (remote: boolean) => void;
  onOpenChange: (open: boolean) => void;
}) {
  const [open, setOpen] = useState(false);
  const [copied, setCopied] = useState(false);
  const [remoteState, setRemoteState] = useState<"disconnected" | "connecting" | "connected">(
    "disconnected",
  );
  const [note, setNote] = useState<string | null>(null);
  // The link the TV plays from. Each opening of the menu makes a fresh link, and a new src on the
  // element starts the TV over from 0:00, so the element keeps this one while it is on a TV.
  const [tvSrc, setTvSrc] = useState<string | null>(null);
  const menuId = useId();
  const caster = useRef<AirPlayVideo>(null);
  const wrap = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const startAt = useRef(at);
  useEffect(() => {
    startAt.current = at;
  }, [at]);
  const can = castAbilities();
  const link = useMutation({
    mutationFn: () =>
      unwrap(
        api.POST("/api/v1/stream/{id}/cast", {
          params: { path: { id } },
          body: audio === null ? {} : { audio },
        }),
      ) as Promise<Link>,
  });
  const toggle = (next: boolean) => {
    setOpen(next);
    onOpenChange(next);
    setCopied(false);
    setNote(null);
    // A fresh link each time the menu opens: the audio may have changed, and links run out.
    if (next) link.mutate();
  };

  useDismiss(open, wrap, () => toggle(false), trigger);

  // The hidden element follows the TV: once connected it plays there from the page's time.
  useEffect(() => {
    const v = caster.current;
    const remote = v?.remote;
    if (!v) return;
    const connected = () => {
      setTvSrc(v.getAttribute("src"));
      setRemoteState("connected");
      onRemote(true);
      v.currentTime = startAt.current;
      void v.play().catch(() => {});
    };
    const connecting = () => {
      setTvSrc(v.getAttribute("src"));
      setRemoteState("connecting");
    };
    const disconnected = () => {
      setTvSrc(null);
      setRemoteState("disconnected");
      onRemote(false);
    };
    const wireless = () => (v.webkitCurrentPlaybackTargetIsWireless ? connected() : disconnected());
    remote?.addEventListener("connect", connected);
    remote?.addEventListener("connecting", connecting);
    remote?.addEventListener("disconnect", disconnected);
    v.addEventListener("webkitcurrentplaybacktargetiswirelesschanged", wireless);
    return () => {
      remote?.removeEventListener("connect", connected);
      remote?.removeEventListener("connecting", connecting);
      remote?.removeEventListener("disconnect", disconnected);
      v.removeEventListener("webkitcurrentplaybacktargetiswirelesschanged", wireless);
    };
  }, [onRemote]);

  const url = link.data?.url;
  const playerUrl = link.data?.http_url ?? url;
  const toTv = () => {
    const v = caster.current;
    if (!v || !url) return;
    if (v.webkitShowPlaybackTargetPicker && !v.remote) {
      v.webkitShowPlaybackTargetPicker();
      return;
    }
    v.remote
      ?.prompt()
      .catch((e: unknown) =>
        setNote(
          e instanceof DOMException && e.name === "NotFoundError"
            ? "No TV was found on this network."
            : e instanceof DOMException && e.name === "NotSupportedError"
              ? "This browser cannot hand this video to a TV. Copy the link into a player app instead."
              : null,
        ),
      );
  };
  const copy = () => {
    if (!playerUrl) return;
    void navigator.clipboard
      ?.writeText(playerUrl)
      .then(() => setCopied(true))
      .catch(() => setNote("The link could not be copied."));
  };
  const intent = can.android && playerUrl ? intentFor(playerUrl) : null;
  // The same link for a desktop player (spec §33): a playlist file, VLC's own scheme, a command.
  const playlist = playerUrl ? playlistText(playerUrl) : null;
  const vlc = playerUrl ? vlcLink(playerUrl) : null;
  const copyText = (text: string | null, what: string) => {
    if (!text) return;
    void navigator.clipboard
      ?.writeText(text)
      .then(() => setNote(`${what} copied.`))
      .catch(() => setNote("It could not be copied."));
  };
  const download = () => {
    if (!playlist) return;
    const href = URL.createObjectURL(new Blob([playlist], { type: "audio/x-mpegurl" }));
    const a = document.createElement("a");
    a.href = href;
    a.download = "predatarr.m3u8";
    a.click();
    setTimeout(() => URL.revokeObjectURL(href), 10_000);
  };

  return (
    <div
      ref={wrap}
      className={s.audioWrap}
      data-visible={visible || remoteState !== "disconnected"}
    >
      <button
        ref={trigger}
        type="button"
        className={s.audioBtn}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={menuId}
        aria-label="Play on another screen"
        onClick={() => toggle(!open)}
      >
        {remoteState === "connected" ? "On TV" : "Cast"}
      </button>
      {/* What the TV is given: never played here, so it loads nothing until a TV asks. */}
      <video
        ref={caster}
        className={s.caster}
        src={tvSrc ?? url}
        preload="none"
        x-webkit-airplay="allow"
        aria-hidden="true"
        tabIndex={-1}
      />
      {open && (
        <div id={menuId} role="menu" aria-label="Play on another screen" className={s.menu}>
          {link.isPending && <p className={s.menuNote}>Making a link…</p>}
          {link.isError && <p className={s.menuNote}>No link could be made. Try again.</p>}
          {url && (can.remote || can.airplay) && (
            <button type="button" role="menuitem" className={s.menuItem} onClick={toTv}>
              {can.airplay && !can.remote ? "AirPlay to a TV" : "Send to a TV"}
            </button>
          )}
          {intent && (
            <a role="menuitem" className={s.menuItem} href={intent}>
              Open in a player app
            </a>
          )}
          {playerUrl && (
            <button type="button" role="menuitem" className={s.menuItem} onClick={copy}>
              {copied ? "Link copied" : "Copy link for a player app"}
            </button>
          )}
          {playlist && !can.android && (
            <>
              <button type="button" role="menuitem" className={s.menuItem} onClick={download}>
                Download a playlist (VLC, mpv, Kodi)
              </button>
              {vlc && (
                <a role="menuitem" className={s.menuItem} href={vlc}>
                  Open in VLC
                </a>
              )}
              <button
                type="button"
                role="menuitem"
                className={s.menuItem}
                onClick={() => copyText(command("vlc", playerUrl ?? ""), "The VLC command")}
              >
                Copy the VLC command
              </button>
              <button
                type="button"
                role="menuitem"
                className={s.menuItem}
                onClick={() => copyText(command("mpv", playerUrl ?? ""), "The mpv command")}
              >
                Copy the mpv command
              </button>
            </>
          )}
          {link.data && (
            <p className={s.menuNote}>
              The link works for 12 hours or until this stream stops.
              {!link.data.http_url &&
                " A TV accepts it only if it trusts this server's certificate; with predatarr's own, allow casting over http in Settings."}
            </p>
          )}
          {note && <p className={s.menuNote}>{note}</p>}
        </div>
      )}
    </div>
  );
}
