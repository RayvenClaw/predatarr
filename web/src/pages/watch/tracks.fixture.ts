/** jsdom has neither text tracks nor cues: the least a video needs for the tracks the page writes. */
export type FakeCue = { startTime: number; endTime: number; text: string };

export type FakeTrack = {
  kind: string;
  label: string;
  mode: string;
  cues: FakeCue[];
  addCue(c: FakeCue): void;
  removeCue(c: FakeCue): void;
};

export class FakeVTTCue {
  constructor(
    public startTime: number,
    public endTime: number,
    public text: string,
  ) {}
}

export function fakeVideo() {
  const tracks: FakeTrack[] = [];
  const list = Object.assign(new EventTarget(), {
    [Symbol.iterator]: () => tracks[Symbol.iterator](),
  });
  Object.defineProperty(list, "length", { get: () => tracks.length });
  const video = Object.assign(new EventTarget(), {
    textTracks: new Proxy(list, {
      get(t, k) {
        if (typeof k === "string" && /^\d+$/.test(k)) return tracks[Number(k)];
        const v: unknown = Reflect.get(t, k, t);
        return typeof v === "function" ? (v as (...a: unknown[]) => unknown).bind(t) : v;
      },
    }),
    addTextTrack(kind: string, label: string) {
      const track: FakeTrack = {
        kind,
        label,
        mode: "disabled",
        cues: [],
        addCue(c) {
          this.cues.push(c);
        },
        removeCue(c) {
          this.cues.splice(this.cues.indexOf(c), 1);
        },
      };
      tracks.push(track);
      return track;
    },
  });
  return { video: video as unknown as HTMLVideoElement, tracks, list };
}
