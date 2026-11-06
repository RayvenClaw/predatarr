/**
 * Turns parsed passes into the steps of one frame for a given film and screen size (§41.2): which
 * passes run (mpv's `//!WHEN` and missing textures skip one), how big each result is, which
 * textures it reads, and which GPU texture holds it. Textures are reused as soon as nothing reads
 * them any more, so a chain of fifty passes holds a handful of frames, not fifty.
 */
import { rpn, ShaderError, STAGES, type Pass, type Size } from "./hook";

/** The film's own frame, uploaded from the video element; not one of the planned textures. */
export const SOURCE = -1;
/** Largest side of any texture planned: a 4K screen at twice the film, with room. */
export const MAX_SIDE = 8192;

export type Input = { name: string; slot: number; size: Size };
export type Step = {
  pass: number;
  /** The name `HOOKED` stands for. */
  hooked: string;
  inputs: Input[];
  slot: number;
  size: Size;
};
export type Plan = { steps: Step[]; slots: Size[]; final: { slot: number; size: Size } };

type Version = { size: Size; made: number; lastUse: number; slot: number };

export function plan(passes: readonly Pass[], native: Size, output: Size): Plan {
  const versions: Version[] = [{ size: native, made: -1, lastUse: -1, slot: SOURCE }];
  const names = new Map<string, number>([
    ["NATIVE", 0],
    ["MAIN", 0],
  ]);
  type Draft = { pass: number; hooked: string; reads: [string, number][]; out: number };
  const drafts: Draft[] = [];
  for (const stage of STAGES) {
    const main = names.get("MAIN") ?? 0;
    names.set(stage, main);
    passes.forEach((p, index) => {
      if (p.hook !== stage) return;
      const resolve = (n: string) => (n === "HOOKED" ? stage : n);
      const size = (n: string): Size | undefined => {
        if (n === "OUTPUT") return output;
        const v = names.get(resolve(n));
        return v === undefined ? undefined : versions[v]?.size;
      };
      const wanted = [...new Set([stage, ...p.binds.map(resolve)])];
      if (wanted.some((n) => !names.has(n))) return;
      if (p.when !== null) {
        let ok: number;
        try {
          ok = rpn(p.when, size);
        } catch {
          return;
        }
        if (!ok) return;
      }
      const hooked = versions[names.get(stage) ?? 0]?.size ?? native;
      const w = p.width === null ? hooked.w : Math.round(rpn(p.width, size));
      const h = p.height === null ? hooked.h : Math.round(rpn(p.height, size));
      if (!(w >= 1 && h >= 1 && w <= MAX_SIDE && h <= MAX_SIDE))
        throw new ShaderError(`${p.desc || "a pass"} wants a ${w}x${h} texture`);
      const reads = wanted.map((n): [string, number] => [n, names.get(n) ?? 0]);
      const step = drafts.length;
      for (const [, v] of reads) {
        const ver = versions[v];
        if (ver) ver.lastUse = step;
      }
      versions.push({ size: { w, h }, made: step, lastUse: step, slot: SOURCE });
      const out = versions.length - 1;
      drafts.push({ pass: index, hooked: stage, reads, out });
      const save = p.save === null || p.save === "HOOKED" ? stage : p.save;
      names.set(save, out);
    });
    names.set("MAIN", names.get(stage) ?? main);
  }
  const finalVersion = names.get("MAIN") ?? 0;
  const last = versions[finalVersion];
  if (last) last.lastUse = Infinity;

  // Every result gets a texture of its size that no live result holds.
  const slots: Size[] = [];
  const holder: (number | null)[] = [];
  const steps: Step[] = drafts.map((d, i) => {
    holder.forEach((v, slot) => {
      if (v !== null && (versions[v]?.lastUse ?? -1) < i) holder[slot] = null;
    });
    const out = versions[d.out];
    if (!out) throw new ShaderError("plan lost a result");
    let slot = holder.findIndex(
      (v, s) => v === null && slots[s]?.w === out.size.w && slots[s]?.h === out.size.h,
    );
    if (slot < 0) {
      slot = slots.length;
      slots.push(out.size);
      holder.push(null);
    }
    holder[slot] = d.out;
    out.slot = slot;
    return {
      pass: d.pass,
      hooked: d.hooked,
      inputs: d.reads.map(([name, v]) => ({
        name,
        slot: versions[v]?.slot ?? SOURCE,
        size: versions[v]?.size ?? native,
      })),
      slot,
      size: out.size,
    };
  });
  return { steps, slots, final: { slot: last?.slot ?? SOURCE, size: last?.size ?? native } };
}
