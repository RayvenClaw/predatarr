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
import { BarButton, BarHead, BarIcon, useBarMenu } from "./BarControls";
import { command, playlistText, vlcLink } from "./players";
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
  onRemote,
  onOpenChange,
}: {
  id: string;
  audio: number | null;
  /** The playing time, seconds: where the TV starts. */
  at: number;
  /** The film went to another screen (true) or came back (false). */
  onRemote: (remote: boolean) => void;
  onOpenChange: (open: boolean) => void;
}) {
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
  const { open, toggle, anchor, trigger, menuProps } = useBarMenu((next) => {
    onOpenChange(next);
    setCopied(false);
    setNote(null);
    // A fresh link each time the menu opens: the audio may have changed, and links run out.
    if (next) link.mutate();
  });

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

  const onTv = remoteState === "connected";
  return (
    <>
      <div ref={anchor} hidden />
      <BarButton
        slot="cast"
        trigger={trigger}
        label="Play on another screen"
        description={onTv ? "Playing on a TV" : undefined}
        tip={onTv ? "Playing on a TV" : "Play on another screen"}
        open={open}
        controls={menuId}
        on={onTv}
        onClick={() => toggle(!open)}
      >
        {/* A screen with waves from its corner; the screen fills while the film is on a TV. */}
        <BarIcon>
          <path d="M3 8.5V6.5A2.5 2.5 0 0 1 5.5 4h13A2.5 2.5 0 0 1 21 6.5v11a2.5 2.5 0 0 1-2.5 2.5H13" />
          <path d="M3 12a8 8 0 0 1 8 8" />
          <path d="M3 16a4 4 0 0 1 4 4" />
          <path d="M3 20h.01" />
          {remoteState !== "disconnected" && (
            <rect
              x="10"
              y="7.5"
              width="7.5"
              height="9"
              rx="1"
              fill="currentColor"
              stroke="none"
              opacity={onTv ? 1 : 0.5}
            />
          )}
        </BarIcon>
      </BarButton>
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
        <div {...menuProps} id={menuId} role="menu" aria-label="Play on another screen">
          <BarHead
            title="Play on another screen"
            note={
              remoteState === "connected"
                ? "On a TV now"
                : remoteState === "connecting"
                  ? "Connecting…"
                  : undefined
            }
          />
          {link.isPending && <p className={s.barNote}>Making a link…</p>}
          {link.isError && <p className={s.barNote}>No link could be made. Try again.</p>}
          {url && (can.remote || can.airplay) && (
            <button type="button" role="menuitem" className={s.barItem} onClick={toTv}>
              {can.airplay && !can.remote ? "AirPlay to a TV" : "Send to a TV"}
            </button>
          )}
          {intent && (
            <a role="menuitem" className={s.barItem} href={intent}>
              Open in a player app
            </a>
          )}
          {playerUrl && (
            <button type="button" role="menuitem" className={s.barItem} onClick={copy}>
              {copied ? "Link copied" : "Copy link for a player app"}
            </button>
          )}
          {playlist && !can.android && (
            <div role="group" aria-label="Desktop players" className={s.barGroup}>
              <div className={s.barGroupName} aria-hidden="true">
                Desktop players
              </div>
              <button type="button" role="menuitem" className={s.barItem} onClick={download}>
                Download a playlist (VLC, mpv, Kodi)
              </button>
              {vlc && (
                <a role="menuitem" className={s.barItem} href={vlc}>
                  Open in VLC
                </a>
              )}
              <button
                type="button"
                role="menuitem"
                className={s.barItem}
                onClick={() => copyText(command("vlc", playerUrl ?? ""), "The VLC command")}
              >
                Copy the VLC command
              </button>
              <button
                type="button"
                role="menuitem"
                className={s.barItem}
                onClick={() => copyText(command("mpv", playerUrl ?? ""), "The mpv command")}
              >
                Copy the mpv command
              </button>
            </div>
          )}
          {link.data && (
            <p className={s.barNote}>
              The link works for 12 hours or until this stream stops.
              {!link.data.http_url &&
                " A TV accepts it only if it trusts this server's certificate; with predatarr's own, allow casting over http in Settings."}
            </p>
          )}
          {note && (
            <p role="status" className={s.barNote}>
              {note}
            </p>
          )}
        </div>
      )}
    </>
  );
}
