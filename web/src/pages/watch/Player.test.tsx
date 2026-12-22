import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render as rtlRender, screen, within } from "@testing-library/react";
import type { ReactElement, ReactNode } from "react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Ready } from "./codec";
import { Player } from "./Player";
import { waitFor } from "@testing-library/react";
import { savePrefs } from "./langPrefs";
import { sameCaption } from "./PlayerExtras";
import { addTrack } from "./subtitleFiles";

/** The cast menu asks the server for its link, so the player needs a query client around it. */
const render = (ui: ReactElement) =>
  rtlRender(ui, {
    wrapper: ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={new QueryClient()}>{children}</QueryClientProvider>
    ),
  });

/**
 * Video.js is replaced by a store the tests drive and by an engine element that records what it
 * was asked to play. What is tested is what predatarr adds around the skin (docs/specs/streaming.md
 * §12.3); the skin itself and hls.js are checked in a real browser (docs/specs/streaming-probe).
 */
const pictures = vi.hoisted(() => ({ fetch: vi.fn() }));
const player = vi.hoisted(() => {
  const listeners = new Set<() => void>();
  let state: Record<string, unknown> = {};
  return {
    video: vi.fn(),
    /** The skin draws its control bar (the shader button goes in it). */
    bar: false,
    get: () => state,
    set(patch: Record<string, unknown>) {
      state = { ...state, ...patch };
      listeners.forEach((l) => l());
    },
    reset(next: Record<string, unknown>) {
      state = next;
    },
    subscribe(l: () => void) {
      listeners.add(l);
      return () => listeners.delete(l);
    },
  };
});

vi.mock("@videojs/react", async () => {
  const { useSyncExternalStore } = await import("react");
  return {
    selectTime: "time",
    selectPlayback: "playback",
    selectControls: "controls",
    selectError: "error",
    selectPlaybackRate: "rate",
    selectTextTrack: "tracks",
    selectSource: "source",
    usePlayer: (sel: string) => useSyncExternalStore(player.subscribe, () => player.get()[sel]),
  };
});
vi.mock("@videojs/react/video", () => ({
  VideoPlayer: ({ children, title }: { children: React.ReactNode; title: string }) => (
    <div data-testid="player" data-title={title}>
      {children}
    </div>
  ),
  VideoSkin: ({ children }: { children: React.ReactNode }) => (
    <div>
      {children}
      {player.bar && (
        <div data-testid="bar">
          <button type="button">Play</button>
          <button type="button" className="video-controls-settings-button">
            Settings
          </button>
        </div>
      )}
    </div>
  ),
}));
vi.mock("@videojs/react/media/hlsjs-video", () => ({
  HlsJsVideo: (props: Record<string, unknown>) => {
    player.video(props);
    return <video data-testid="video" />;
  },
}));
vi.mock("@videojs/react/video/skin.css", () => ({}));
vi.mock("./pictures", async (orig) => {
  const real = await orig<typeof import("./pictures")>();
  return { ...real, fetchPictures: pictures.fetch };
});

const release = "Film.2020.1080p.WEB";

function ready(over: Partial<Ready> = {}): Ready {
  return {
    release_name: release,
    resume_key: "opaque",
    copy_key: "opaque",
    duration_ms: 7_200_000,
    segments: 1500,
    video_codec: "avc1.640028",
    width: 1920,
    height: 1080,
    video_range: "SDR",
    audio: [
      {
        index: 0,
        codec: "mp4a.40.2",
        language: "eng",
        name: "",
        channels: 6,
        sample_rate: 48_000,
        default: true,
        converted_from: null,
      },
      {
        index: 1,
        codec: "ac-3",
        language: "deu",
        name: "Deutsch",
        channels: 2,
        sample_rate: 48_000,
        default: false,
        converted_from: null,
      },
    ],
    subtitles: [],
    image_subtitles: [],
    chapters: [],
    health: { verdict: "ok", missing: 0, sampled: 20, mbps: 12, bitrate_mbps: 3, slow: false },
    video_converted: false,
    previews: false,
    missing_articles: 0,
    unavailable_articles: 0,
    gap_bytes: 0,
    silent_audio_frames: 0,
    ...over,
  };
}

const eng = { id: "t1", kind: "subtitles", label: "English", language: "eng", mode: "showing" };
const old = "http://x/api/v1/stream/s1/master.m3u8?audio=0";

function freshState(over: Record<string, unknown> = {}) {
  return {
    time: { currentTime: 0, duration: 7200 },
    playback: { paused: true, waiting: false },
    controls: { controlsVisible: true, requestControlsLock: vi.fn(() => vi.fn()) },
    rate: { playbackRate: 1, setPlaybackRate: vi.fn() },
    tracks: { textTrackList: [], selectSubtitlesTrack: vi.fn() },
    source: { canPlay: true, currentSrc: old },
    ...over,
  };
}

function setup(r: Ready = ready(), audio: number | null = 0, startAt = 0) {
  return render(<Player id="s1" ready={r} initialAudio={audio} startAt={startAt} />);
}

/** What the engine element was last given. */
function given() {
  const p = player.video.mock.lastCall?.[0] as {
    source: { src: string; engine: { hlsJs: Record<string, unknown> } };
    autoPlay: boolean;
  };
  return { src: p.source.src, hls: p.source.engine.hlsJs, autoPlay: p.autoPlay };
}

beforeEach(() => {
  localStorage.clear();
  player.video.mockClear();
  player.reset(freshState());
});
afterEach(() => {
  vi.restoreAllMocks();
});

describe("the poster button", () => {
  const button = () => screen.queryByRole("button", { name: "Use this frame as poster" });
  const at = (paused: boolean, currentTime: number) => {
    player.reset(
      freshState({
        time: { currentTime, duration: 7200 },
        playback: { paused, waiting: false },
      }),
    );
  };

  it("shows while the film is paused somewhere, and gives the frame's owner the element", async () => {
    at(true, 90);
    const onFrame = vi.fn();
    const onVideo = vi.fn();
    render(
      <Player
        id="s1"
        ready={ready()}
        initialAudio={0}
        startAt={0}
        onFrame={onFrame}
        onVideo={onVideo}
      />,
    );
    expect(onVideo).toHaveBeenCalledWith(screen.getByTestId("video"));
    await userEvent.click(button() as HTMLElement);
    expect(onFrame).toHaveBeenCalledOnce();
  });

  it("stays away while it plays, before it started, and without a place to put it", () => {
    const onFrame = vi.fn();
    const shown = (paused: boolean, time: number, frame?: () => void) => {
      at(paused, time);
      const r = render(
        <Player id="s1" ready={ready()} initialAudio={0} startAt={0} onFrame={frame} />,
      );
      const there = button() !== null;
      r.unmount();
      return there;
    };
    expect(shown(false, 90, onFrame)).toBe(false);
    expect(shown(true, 0, onFrame)).toBe(false);
    expect(shown(true, 90)).toBe(false);
  });
});

describe("the media", () => {
  it("plays the master playlist of the chosen audio track from the start position", () => {
    setup(ready(), 1, 2472);
    const g = given();
    expect(g.src).toMatch(/\/api\/v1\/stream\/s1\/master\.m3u8\?audio=1$/);
    expect(g.hls.startPosition).toBe(2472);
    expect(g.hls.startFragPrefetch).toBe(true);
    expect(g.autoPlay).toBe(true);
  });

  it("lets hls.js choose the start when there is no saved position, and plays without sound", () => {
    setup(ready(), null, 0);
    const g = given();
    expect(g.src).toMatch(/master\.m3u8$/);
    expect(g.hls.startPosition).toBe(-1);
  });

  it("tells the page when the film can play", () => {
    player.reset(freshState({ source: { canPlay: false, currentSrc: "" } }));
    const onCanPlay = vi.fn();
    render(<Player id="s1" ready={ready()} initialAudio={0} startAt={0} onCanPlay={onCanPlay} />);
    expect(onCanPlay).not.toHaveBeenCalled();
    act(() => player.set({ source: { canPlay: true, currentSrc: old } }));
    expect(onCanPlay).toHaveBeenCalled();
  });

  it("keeps hls.js off workers (the policy has no worker-src) and titles the player", () => {
    setup();
    expect(given().hls.enableWorker).toBe(false);
    expect(screen.getByTestId("player").getAttribute("data-title")).toBe(release);
  });
});

describe("the audio menu", () => {
  it("lists the tracks with language, codec and channels and marks the playing one", async () => {
    const user = userEvent.setup();
    setup();
    await user.click(screen.getByRole("button", { name: "Audio track" }));
    const items = within(screen.getByRole("menu", { name: "Audio track" })).getAllByRole(
      "menuitemradio",
    );
    expect(items.map((i) => i.textContent)).toEqual([
      "ENG · AAC · 6 channels",
      "Deutsch · Dolby Digital (AC-3) · stereo",
    ]);
    expect(items.map((i) => i.getAttribute("aria-checked"))).toEqual(["true", "false"]);
  });

  it("marks the tracks this browser cannot decode and does not switch to them", async () => {
    const user = userEvent.setup();
    render(<Player id="s1" ready={ready()} initialAudio={0} startAt={0} playable={[0]} />);
    await user.click(screen.getByRole("button", { name: "Audio track" }));
    const german = screen.getByRole("menuitemradio", { name: /Deutsch/ });
    expect(german.textContent).toBe("Deutsch · Dolby Digital (AC-3) · stereo · cannot play here");
    expect((german as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByRole("menuitemradio", { name: /ENG/ }).textContent).not.toContain("cannot");
  });

  it("is not offered when there is nothing to choose", () => {
    setup(ready({ audio: ready().audio.slice(0, 1) }));
    expect(screen.queryByRole("button", { name: "Audio track" })).toBeNull();
  });

  it("fades with the controls but stays in the page, so a touch can wake and reach it", () => {
    player.set({ controls: { controlsVisible: false, requestControlsLock: vi.fn() } });
    setup();
    const wrap = screen.getByRole("button", { name: "Audio track", hidden: true }).parentElement;
    expect(wrap?.getAttribute("data-visible")).toBe("false");
    act(() => player.set({ controls: { controlsVisible: true, requestControlsLock: vi.fn() } }));
    expect(wrap?.getAttribute("data-visible")).toBe("true");
  });

  it("keeps the controls up while the menu is open", async () => {
    const release = vi.fn();
    const lock = vi.fn(() => release);
    player.set({ controls: { controlsVisible: true, requestControlsLock: lock } });
    const user = userEvent.setup();
    setup();
    expect(lock).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Audio track" }));
    expect(lock).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("menuitemradio", { name: /ENG/ }));
    expect(release).toHaveBeenCalledTimes(1);
  });
});

describe("the audio menu", () => {
  it("closes on Escape and on a press elsewhere, and takes the arrow keys", async () => {
    const user = userEvent.setup();
    setup();
    const button = await screen.findByRole("button", { name: "Audio track" });
    await user.click(button);
    const items = screen.getAllByRole("menuitemradio");
    expect(document.activeElement).toBe(items.find((i) => i.ariaChecked === "true") ?? items[0]);
    await user.keyboard("{ArrowDown}");
    expect(items).toContain(document.activeElement);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(button);
    await user.click(button);
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("menu")).toBeNull();
  });
});

describe("the cast and subtitle file menus", () => {
  it.each([
    ["Play on another screen", "Play on another screen"],
    ["Add subtitles", "Add subtitles"],
  ])(
    "%s closes on Escape and on a press elsewhere, giving the controls back",
    async (name, menu) => {
      vi.stubGlobal(
        "fetch",
        vi.fn(() => new Promise(() => {})),
      );
      const release = vi.fn();
      const lock = vi.fn(() => release);
      player.set({ controls: { controlsVisible: true, requestControlsLock: lock } });
      const user = userEvent.setup();
      setup();
      const button = screen.getByRole("button", { name });
      await user.click(button);
      expect(screen.getByRole("menu", { name: menu })).toBeTruthy();
      expect(lock).toHaveBeenCalledTimes(1);
      await user.keyboard("{Escape}");
      expect(screen.queryByRole("menu", { name: menu })).toBeNull();
      expect(release).toHaveBeenCalledTimes(1);
      expect(document.activeElement).toBe(button);
      await user.click(button);
      expect(screen.getByRole("menu", { name: menu })).toBeTruthy();
      fireEvent.pointerDown(document.body);
      expect(screen.queryByRole("menu", { name: menu })).toBeNull();
      expect(release).toHaveBeenCalledTimes(2);
      vi.unstubAllGlobals();
    },
  );
});

describe("switching the audio track", () => {
  async function pickGerman() {
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Audio track" }));
    await user.click(screen.getByRole("menuitemradio", { name: /Deutsch/ }));
  }

  it("loads the other playlist at the current time and keeps playing", async () => {
    player.set({ time: { currentTime: 1234.5, duration: 7200 }, playback: { paused: false } });
    setup();
    await pickGerman();
    const g = given();
    expect(g.src).toMatch(/master\.m3u8\?audio=1$/);
    expect(g.hls.startPosition).toBe(1234.5);
    expect(g.autoPlay).toBe(true);
  });

  it("does not start a video that was paused", async () => {
    player.set({ time: { currentTime: 99, duration: 7200 }, playback: { paused: true } });
    setup();
    await pickGerman();
    expect(given().autoPlay).toBe(false);
    expect(given().hls.startPosition).toBe(99);
  });

  it("does nothing when the playing track is picked again", async () => {
    const user = userEvent.setup();
    setup();
    const before = player.video.mock.calls.length;
    await user.click(screen.getByRole("button", { name: "Audio track" }));
    await user.click(screen.getByRole("menuitemradio", { name: /ENG/ }));
    expect(player.video.mock.calls.length).toBe(before);
    expect(given().src).toMatch(/audio=0$/);
  });

  it("puts the speed and the caption track back once the new source can play", async () => {
    const rate = { playbackRate: 1.5, setPlaybackRate: vi.fn() };
    const tracks = { textTrackList: [eng], selectSubtitlesTrack: vi.fn() };
    player.set({ rate, tracks, playback: { paused: false } });
    setup();
    await pickGerman();
    // Still the old source: nothing is applied to it.
    expect(rate.setPlaybackRate).not.toHaveBeenCalled();
    act(() => player.set({ source: { canPlay: false, currentSrc: "" } }));
    // The new source brings its own track objects.
    const again = { ...eng, id: "t9", mode: "disabled" };
    act(() => player.set({ tracks: { ...tracks, textTrackList: [again] } }));
    expect(tracks.selectSubtitlesTrack).not.toHaveBeenCalled();
    act(() => player.set({ source: { canPlay: true, currentSrc: old.replace("=0", "=1") } }));
    expect(rate.setPlaybackRate).toHaveBeenCalledWith(1.5);
    expect(tracks.selectSubtitlesTrack).toHaveBeenCalledWith("t9");
  });

  it("restores only once", async () => {
    const rate = { playbackRate: 2, setPlaybackRate: vi.fn() };
    player.set({ rate });
    setup();
    await pickGerman();
    act(() => player.set({ source: { canPlay: true, currentSrc: old.replace("=0", "=1") } }));
    act(() => player.set({ time: { currentTime: 5, duration: 7200 } }));
    expect(rate.setPlaybackRate).toHaveBeenCalledTimes(1);
  });

  it("keeps the place it resumes at, and starting by itself, before the first picture", async () => {
    // Until hls.js has its first segment the element is at 0 and paused, also with autoplay.
    player.set({ time: { currentTime: 0, duration: 0 }, playback: { paused: true } });
    setup(ready(), 0, 3600);
    await pickGerman();
    const g = given();
    expect(g.src).toMatch(/master\.m3u8\?audio=1$/);
    expect(g.hls.startPosition).toBe(3600);
    expect(g.autoPlay).toBe(true);
  });
});

describe("the subtitles to start with", () => {
  it("picks the file's track by its place even when a saved file came in first", () => {
    savePrefs({ audio: "", subs: "de", byAudio: {} });
    // A file kept with the library entry, added by the page before hls.js made its tracks.
    const video = {
      textTracks: [],
      addTextTrack: (kind: string, label: string, language: string) => ({
        kind,
        label,
        language,
        mode: "disabled",
        addCue: () => {},
      }),
    } as unknown as HTMLVideoElement;
    addTrack(
      video,
      { id: 4, language: "eng", name: "Film.en.srt", forced: false, cues: [] },
      false,
    );
    const sub = (id: string, label: string, language: string) => ({
      id,
      kind: "subtitles",
      label,
      language,
      mode: "disabled",
    });
    const tracks = {
      textTrackList: [
        sub("p1", "Film.en.srt", "eng"),
        sub("t1", "English", "eng"),
        sub("t2", "Deutsch", "deu"),
      ],
      selectSubtitlesTrack: vi.fn(),
    };
    player.set({ tracks });
    const s = (index: number, language: string, name: string) => ({
      index,
      language,
      name,
      default: false,
      forced: false,
      external: false,
    });
    setup(ready({ subtitles: [s(0, "eng", "English"), s(1, "deu", "Deutsch")] }));
    expect(tracks.selectSubtitlesTrack).toHaveBeenCalledWith("t2");
  });
});

describe("sameCaption", () => {
  const tracks = [
    { id: "a", language: "eng", label: "English" },
    { id: "b", language: "deu", label: "Deutsch" },
  ];
  it("finds the track by language and name", () => {
    expect(sameCaption(tracks, { language: "deu", label: "Deutsch" })?.id).toBe("b");
  });
  it("finds nothing for another name, or when none was showing", () => {
    expect(sameCaption(tracks, { language: "deu", label: "Forced" })).toBeUndefined();
    expect(sameCaption(tracks, null)).toBeUndefined();
  });
});

describe("status, position and lock screen", () => {
  it("says why it waits when Usenet asked to try later", () => {
    player.set({ playback: { paused: false, waiting: true } });
    render(
      <Player
        id="s1"
        ready={ready()}
        initialAudio={0}
        startAt={0}
        waitNote="Usenet asked predatarr to try later."
      />,
    );
    expect(screen.getByRole("status").textContent).toBe(
      "Waiting for Usenet…Usenet asked predatarr to try later.",
    );
  });

  it("says it is waiting for Usenet while the picture stalls", () => {
    player.set({ playback: { paused: false, waiting: true } });
    setup();
    expect(screen.getByRole("status").textContent).toBe("Waiting for Usenet…");
  });

  it("does not blame Usenet while a saved film loads from this server", () => {
    player.set({ playback: { paused: false, waiting: true } });
    render(<Player id="s1" ready={ready()} initialAudio={0} startAt={0} fromDisk />);
    expect(screen.getByRole("status").textContent).toBe("Loading from this server…");
  });

  it("says nothing while paused, even if buffering", () => {
    player.set({ playback: { paused: true, waiting: true } });
    setup();
    expect(screen.queryByRole("status")).toBeNull();
  });

  const saved = () =>
    (
      JSON.parse(localStorage.getItem("predatarr.watch.resume.v2") ?? "{}") as Record<
        string,
        { t: number }
      >
    ).opaque?.t;

  it("saves the position every five seconds while playing, and when paused", () => {
    player.set({ playback: { paused: false } });
    setup();
    act(() => player.set({ time: { currentTime: 900, duration: 7200 } }));
    expect(saved()).toBe(900);
    act(() => player.set({ time: { currentTime: 902, duration: 7200 } }));
    expect(saved()).toBe(900);
    act(() => player.set({ time: { currentTime: 906, duration: 7200 } }));
    expect(saved()).toBe(906);
    act(() => player.set({ time: { currentTime: 907, duration: 7200 } }));
    act(() => player.set({ playback: { paused: true } }));
    expect(saved()).toBe(907);
  });

  describe("the position for other devices", () => {
    const puts = () => {
      const seen: Request[] = [];
      vi.stubGlobal("fetch", (r: Request) => {
        if (r.method === "PUT") seen.push(r);
        return Promise.resolve(new Response(null, { status: 204 }));
      });
      return seen;
    };
    const seconds = async (r: Request | undefined) =>
      ((await r?.clone().json()) as { seconds: number } | undefined)?.seconds;
    afterEach(() => vi.unstubAllGlobals());

    it("goes to the server one last time when the player goes away", async () => {
      const seen = puts();
      player.set({ playback: { paused: false } });
      const { unmount } = setup();
      act(() => player.set({ time: { currentTime: 900, duration: 7200 } }));
      act(() => player.set({ time: { currentTime: 960, duration: 7200 } }));
      // Shared at 900; 960 waits for the next half minute.
      expect(seen).toHaveLength(1);
      unmount();
      expect(seen).toHaveLength(2);
      expect(await seconds(seen[1])).toBe(960);
      expect(seen[1]?.keepalive).toBe(true);
    });

    it("goes to the server when the page is hidden or closed", async () => {
      const seen = puts();
      player.set({ playback: { paused: false } });
      setup();
      act(() => player.set({ time: { currentTime: 900, duration: 7200 } }));
      act(() => player.set({ time: { currentTime: 1000, duration: 7200 } }));
      window.dispatchEvent(new Event("pagehide"));
      expect(seen).toHaveLength(2);
      expect(await seconds(seen[1])).toBe(1000);
      expect(seen[1]?.keepalive).toBe(true);
    });
  });

  it("shows the release name on the lock screen and clears it again", () => {
    const session = { metadata: null as { title: string } | null };
    vi.stubGlobal(
      "MediaMetadata",
      class {
        constructor(public init: { title: string }) {
          this.title = init.title;
        }
        title: string;
      },
    );
    Object.defineProperty(navigator, "mediaSession", { value: session, configurable: true });
    const { unmount } = setup();
    expect(session.metadata?.title).toBe(release);
    unmount();
    expect(session.metadata).toBeNull();
    vi.unstubAllGlobals();
  });

  describe("image subtitles", () => {
    // The test above leaves navigator.mediaSession in place but takes MediaMetadata away again.
    beforeEach(() => {
      vi.stubGlobal("MediaMetadata", vi.fn());
    });
    afterEach(() => {
      vi.unstubAllGlobals();
    });
    const withPictures = (over: Partial<Ready> = {}) =>
      ready({
        image_subtitles: [
          {
            index: 0,
            language: "eng",
            name: "English",
            default: false,
            forced: false,
            external: false,
          },
          { index: 1, language: "deu", name: "", default: false, forced: false, external: false },
        ],
        ...over,
      });
    const segment = {
      from_ms: 0,
      to_ms: 4000,
      complete: true,
      cues: [
        {
          start_ms: 1000,
          end_ms: 3500,
          frame_width: 1920,
          frame_height: 1080,
          pictures: [
            { x: 960, y: 540, width: 192, height: 108, src: "data:image/png;base64,AA==" },
          ],
        },
      ],
    };

    it("offers a menu only when the file has picture tracks, Off first", async () => {
      const user = userEvent.setup();
      setup(ready());
      expect(screen.queryByRole("button", { name: "Picture subtitles" })).toBeNull();
      setup(withPictures());
      await user.click(screen.getByRole("button", { name: "Picture subtitles" }));
      const items = within(screen.getByRole("menu", { name: "Picture subtitles" })).getAllByRole(
        "menuitemradio",
      );
      expect(items.map((i) => i.textContent)).toEqual(["Off", "English", "deu"]);
      expect(items[0]?.getAttribute("aria-checked")).toBe("true");
    });

    it("asks for the track chosen and lays its picture by fractions of the subtitle's frame", async () => {
      pictures.fetch.mockResolvedValue(segment);
      player.set({ time: { currentTime: 2, duration: 7200 } });
      const user = userEvent.setup();
      setup(withPictures());
      expect(pictures.fetch).not.toHaveBeenCalled();
      await user.click(screen.getByRole("button", { name: "Picture subtitles" }));
      await user.click(screen.getByRole("menuitemradio", { name: "English" }));
      await waitFor(() => expect(pictures.fetch).toHaveBeenCalled());
      expect(pictures.fetch.mock.calls[0]?.slice(0, 3)).toEqual(["s1", 0, 2000]);
      const img = await waitFor(() => {
        const el = document.querySelector("img[src^='data:image/png']") as HTMLElement | null;
        if (!el) throw new Error("no picture");
        return el;
      });
      expect([img.style.left, img.style.top, img.style.width, img.style.height]).toEqual([
        "50%",
        "50%",
        "10%",
        "10%",
      ]);
    });

    it("lets a slow answer finish while the film plays on, and cancels it only on leaving", async () => {
      const signals: AbortSignal[] = [];
      pictures.fetch.mockImplementation(
        (_id: string, _k: number, _at: number, signal: AbortSignal) => {
          signals.push(signal);
          return new Promise(() => {});
        },
      );
      player.set({ time: { currentTime: 2, duration: 7200 } });
      const english = {
        index: 0,
        language: "eng",
        name: "English",
        default: true,
        forced: false,
        external: false,
      };
      const { unmount } = setup(withPictures({ image_subtitles: [english] }));
      await waitFor(() => expect(pictures.fetch).toHaveBeenCalledTimes(2));
      // Seconds of playback in half-second steps: the same two seconds are still being asked for.
      for (const t of [2.1, 2.6, 3.1, 3.6]) {
        act(() => player.set({ time: { currentTime: t, duration: 7200 } }));
      }
      expect(signals.slice(0, 2).map((s) => s.aborted)).toEqual([false, false]);
      const asked = pictures.fetch.mock.calls.map((c) => Math.floor((c[2] as number) / 1000));
      expect(new Set(asked).size).toBe(asked.length);
      unmount();
      expect(signals.every((s) => s.aborted)).toBe(true);
    });

    it("starts on the file's default or forced track", async () => {
      pictures.fetch.mockResolvedValue(segment);
      player.set({ time: { currentTime: 2, duration: 7200 } });
      setup(
        withPictures({
          image_subtitles: [
            {
              index: 1,
              language: "deu",
              name: "Forced",
              default: false,
              forced: true,
              external: false,
            },
          ],
        }),
      );
      await waitFor(() => expect(pictures.fetch.mock.calls[0]?.[1]).toBe(1));
    });

    it("shows nothing after the cue ends or before it starts", async () => {
      pictures.fetch.mockResolvedValue(segment);
      player.set({ time: { currentTime: 3.8, duration: 7200 } });
      setup(
        withPictures({
          image_subtitles: [
            {
              index: 0,
              language: "eng",
              name: "English",
              default: true,
              forced: false,
              external: false,
            },
          ],
        }),
      );
      await waitFor(() => expect(pictures.fetch).toHaveBeenCalled());
      expect(document.querySelector("img[src^='data:image/png']")).toBeNull();
    });
  });
});

describe("the picture shader menu", () => {
  const SHADER_KEY = "predatarr.watch.shader.v1";
  // The lock screen tests above leave navigator.mediaSession in place.
  beforeEach(() => {
    vi.stubGlobal("MediaMetadata", vi.fn());
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });
  const canvas = () => document.querySelector("canvas");
  const open = async (user: ReturnType<typeof userEvent.setup>) => {
    await user.click(screen.getByRole("button", { name: "Picture shader" }));
    return within(screen.getByRole("menu", { name: "Picture shader" }));
  };

  it("is off by default and lists the shipped shaders by what they are for", async () => {
    const user = userEvent.setup();
    setup();
    expect(canvas()).toBeNull();
    const menu = await open(user);
    const items = menu.getAllByRole("menuitemradio");
    expect(items[0]?.textContent).toBe("Off");
    expect(items[0]?.getAttribute("aria-checked")).toBe("true");
    expect(items.map((i) => i.firstChild?.textContent)).toEqual([
      "Off",
      "Anime4K A",
      "Anime4K B",
      "Anime4K C",
      "Anime4K A (light)",
      "Anime4K lines",
      "FSR 1.0",
      "Sharpen",
      "Sharpen (strong)",
      "Deband + FSR 1.0",
      "Deband",
    ]);
    const sections = menu.getAllByRole("group");
    expect(sections.map((g) => g.getAttribute("aria-label"))).toEqual([
      "Anime",
      "Films and series",
      "Any video",
    ]);
    expect(
      within(sections[1] as HTMLElement)
        .getAllByRole("menuitemradio")
        .map((i) => i.firstChild?.textContent),
    ).toEqual(["FSR 1.0", "Sharpen", "Sharpen (strong)", "Deband + FSR 1.0"]);
    expect(
      menu.getByRole("menuitemradio", { name: "FSR 1.0" }).getAttribute("aria-description"),
    ).toBe("Sharper upscaling for 720p and 1080p on a bigger screen");
  });

  it("sits in the skin's control bar, just before its settings button", async () => {
    player.bar = true;
    try {
      const user = userEvent.setup();
      setup();
      const bar = screen.getByTestId("bar");
      const button = within(bar).getByRole("button", { name: "Picture shader" });
      const settings = within(bar).getByRole("button", { name: "Settings" });
      expect(button.compareDocumentPosition(settings) & Node.DOCUMENT_POSITION_FOLLOWING).toBe(
        Node.DOCUMENT_POSITION_FOLLOWING,
      );
      expect(screen.getAllByRole("button", { name: "Picture shader" })).toHaveLength(1);
      // The menu itself is over the film, outside the bar; a press on the button closes it again.
      await user.click(button);
      const menu = screen.getByRole("menu", { name: "Picture shader" });
      expect(bar.contains(menu)).toBe(false);
      await user.click(button);
      expect(screen.queryByRole("menu")).toBeNull();
    } finally {
      player.bar = false;
    }
  });

  it("puts adding subtitles and casting in the bar too, in a fixed order", () => {
    player.bar = true;
    try {
      setup();
      const bar = screen.getByTestId("bar");
      const names = within(bar)
        .getAllByRole("button")
        .map((b) => b.getAttribute("aria-label") ?? b.textContent);
      expect(names).toEqual([
        "Play",
        "Add subtitles",
        "Play on another screen",
        "Picture shader",
        "Settings",
      ]);
      // Each once: nothing is left in the row over the film.
      for (const name of ["Add subtitles", "Play on another screen"])
        expect(screen.getAllByRole("button", { name })).toHaveLength(1);
    } finally {
      player.bar = false;
    }
  });

  it("keeps the bar buttons together above the bar when the skin has no settings button", () => {
    setup();
    const add = screen.getByRole("button", { name: "Add subtitles" });
    const row = add.closest("[data-visible]") as HTMLElement;
    expect(row).toBeTruthy();
    expect(row.hidden).toBe(false);
    expect(
      within(row)
        .getAllByRole("button")
        .map((b) => b.getAttribute("aria-label")),
    ).toEqual(["Add subtitles", "Play on another screen", "Picture shader"]);
  });

  it("says which shader runs, on its button and for a moment over the film", async () => {
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
    vi.stubGlobal(
      "fetch",
      vi.fn(() => new Promise(() => {})),
    );
    const user = userEvent.setup();
    setup();
    const button = screen.getByRole("button", { name: "Picture shader" });
    expect(button.getAttribute("aria-description")).toBe("Off");
    expect(button.getAttribute("data-on")).toBe("false");
    await user.click((await open(user)).getByRole("menuitemradio", { name: "Anime4K C" }));
    expect(button.getAttribute("aria-description")).toBe("Anime4K C");
    expect(button.getAttribute("data-on")).toBe("true");
    expect(screen.getByRole("status").textContent).toBe("Anime4K C");
    expect(document.activeElement).toBe(button);
    await waitFor(() => expect(screen.queryByText("Anime4K C", { selector: "p" })).toBeNull());
  });

  it("is used from the keyboard: arrows, Home and End move, Escape closes", async () => {
    const user = userEvent.setup();
    setup();
    const menu = await open(user);
    expect(document.activeElement).toBe(menu.getByRole("menuitemradio", { name: "Off" }));
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(menu.getByRole("menuitemradio", { name: "Anime4K A" }));
    await user.keyboard("{ArrowUp}{ArrowUp}");
    expect(document.activeElement).toBe(menu.getByRole("menuitemradio", { name: "Deband" }));
    await user.keyboard("{Home}");
    expect(document.activeElement).toBe(menu.getByRole("menuitemradio", { name: "Off" }));
    await user.keyboard("{End}");
    expect(document.activeElement).toBe(menu.getByRole("menuitemradio", { name: "Deband" }));
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Picture shader" }));
  });

  it("puts the shaded picture over the video when one is picked, and remembers it per release", async () => {
    // No WebGL here: only the canvas and the choice are checked, the failure below.
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
    vi.stubGlobal(
      "fetch",
      vi.fn(() => new Promise(() => {})),
    );
    const user = userEvent.setup();
    setup();
    await user.click((await open(user)).getByRole("menuitemradio", { name: "FSR 1.0" }));
    expect(canvas()?.getAttribute("aria-hidden")).toBe("true");
    expect(JSON.parse(localStorage.getItem(SHADER_KEY) ?? "{}")).toEqual({ opaque: "fsr" });
    await user.click((await open(user)).getByRole("menuitemradio", { name: "Off" }));
    expect(canvas()).toBeNull();
    expect(localStorage.getItem(SHADER_KEY)).toBe("{}");
  });

  it("starts with the release's own pick, and another release starts off", () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(() => new Promise(() => {})),
    );
    localStorage.setItem(SHADER_KEY, JSON.stringify({ opaque: "a4k-a" }));
    const { unmount } = setup();
    expect(canvas()).not.toBeNull();
    unmount();
    setup(ready({ copy_key: "another" }));
    expect(canvas()).toBeNull();
  });

  it("turns itself off with the reason when the browser cannot run it", async () => {
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const shader = "//!HOOK MAIN\n//!BIND HOOKED\nvec4 hook() { return HOOKED_tex(HOOKED_pos); }\n";
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(shader)),
    );
    const user = userEvent.setup();
    setup();
    await user.click((await open(user)).getByRole("menuitemradio", { name: "Sharpen" }));
    expect(await screen.findByText("Shader off: this browser has no WebGL2.")).toBeTruthy();
    expect(canvas()).toBeNull();
    const menu = await open(user);
    expect(menu.getByRole("menuitemradio", { name: "Off" }).getAttribute("aria-checked")).toBe(
      "true",
    );
  });

  it("says only that it could not start when the files do not load", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        throw new TypeError("Failed to fetch https://secret.example/");
      }),
    );
    const user = userEvent.setup();
    setup();
    await user.click((await open(user)).getByRole("menuitemradio", { name: "Deband" }));
    expect(await screen.findByText("Shader off: it could not start.")).toBeTruthy();
  });
});

describe("recovering from errors (§12.8)", () => {
  // The lock screen tests above leave navigator.mediaSession in place.
  beforeEach(() => {
    vi.stubGlobal("MediaMetadata", vi.fn());
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });
  type Handler = (e: string, data: unknown) => void;
  /** An adapter as Video.js hands it to `mediaRef`, with an engine the test raises events on. */
  function adapter() {
    const handlers = new Map<string, Handler[]>();
    const engine = {
      levels: [{ fragmentError: 3 }],
      url: "u",
      media: { currentTime: 42 },
      on: (e: string, fn: Handler) => handlers.set(e, [...(handlers.get(e) ?? []), fn]),
      off: (e: string, fn: Handler) =>
        handlers.set(
          e,
          (handlers.get(e) ?? []).filter((h) => h !== fn),
        ),
      startLoad: vi.fn(),
      loadSource: vi.fn(),
      recoverMediaError: vi.fn(),
      swapAudioCodec: vi.fn(),
    };
    const target = Object.assign(new EventTarget(), { engine });
    const emit = (e: string, data: object) => (handlers.get(e) ?? []).forEach((h) => h(e, data));
    return { target, engine, emit };
  }
  const mediaRef = () =>
    (player.video.mock.lastCall?.[0] as { mediaRef: (a: unknown) => void } | undefined)?.mediaRef ??
    (() => {
      throw new Error("no player");
    });

  it("gives hls.js Usenet-length segment retries", () => {
    setup();
    const policy = given().hls.fragLoadPolicy as { default: { maxTimeToFirstByteMs: number } };
    expect(policy.default.maxTimeToFirstByteMs).toBeGreaterThanOrEqual(60_000);
  });

  it("says Reconnecting over a fatal segment error, and loads again where it stopped", () => {
    vi.useFakeTimers();
    try {
      setup();
      const a = adapter();
      act(() => mediaRef()(a.target));
      act(() =>
        a.emit("hlsError", {
          type: "networkError",
          details: "fragLoadError",
          fatal: true,
          response: { code: 502 },
        }),
      );
      expect(screen.getByRole("status").textContent).toContain("Reconnecting…");
      act(() => vi.advanceTimersByTime(2_000));
      expect(a.engine.startLoad).toHaveBeenCalledWith(42);
      act(() => a.emit("hlsFragBuffered", { frag: { type: "main" } }));
      expect(screen.queryByText("Reconnecting…")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("follows the engine a new source makes", () => {
    setup();
    const a = adapter();
    act(() => mediaRef()(a.target));
    const second = adapter();
    a.target.engine = second.engine;
    act(() => {
      a.target.dispatchEvent(new Event("loadstart"));
    });
    act(() =>
      second.emit("hlsError", { type: "networkError", details: "fragLoadError", fatal: false }),
    );
    expect(screen.getByRole("status").textContent).toContain("Reconnecting…");
  });

  it("closes Video.js's error dialog while it reconnects", () => {
    const dismissError = vi.fn();
    player.reset(freshState({ error: { error: { message: "x" }, dismissError } }));
    setup();
    const a = adapter();
    act(() => mediaRef()(a.target));
    act(() => a.emit("hlsError", { type: "networkError", details: "fragLoadError", fatal: false }));
    expect(dismissError).toHaveBeenCalled();
  });
});
