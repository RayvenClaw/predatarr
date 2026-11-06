/**
 * The shader code and files, loaded only once a viewer picks a shader (§41): a chunk of its own
 * that the build never prefetches, and GLSL files fetched from the server's own assets.
 */
import clamp from "./glsl/anime4k/Anime4K_Clamp_Highlights.glsl?url&no-inline";
import darken from "./glsl/anime4k/Anime4K_Darken_Fast.glsl?url&no-inline";
import restoreM from "./glsl/anime4k/Anime4K_Restore_CNN_M.glsl?url&no-inline";
import restoreS from "./glsl/anime4k/Anime4K_Restore_CNN_S.glsl?url&no-inline";
import restoreSoftM from "./glsl/anime4k/Anime4K_Restore_CNN_Soft_M.glsl?url&no-inline";
import thin from "./glsl/anime4k/Anime4K_Thin_Fast.glsl?url&no-inline";
import down2 from "./glsl/anime4k/Anime4K_AutoDownscalePre_x2.glsl?url&no-inline";
import down4 from "./glsl/anime4k/Anime4K_AutoDownscalePre_x4.glsl?url&no-inline";
import upDenoiseM from "./glsl/anime4k/Anime4K_Upscale_Denoise_CNN_x2_M.glsl?url&no-inline";
import upM from "./glsl/anime4k/Anime4K_Upscale_CNN_x2_M.glsl?url&no-inline";
import upS from "./glsl/anime4k/Anime4K_Upscale_CNN_x2_S.glsl?url&no-inline";
import cas from "./glsl/cas.glsl?url&no-inline";
import deband from "./glsl/deband.glsl?url&no-inline";
import fsr from "./glsl/fsr.glsl?url&no-inline";
import type { PresetId } from "./catalogue";
import { parseHooks, ShaderError, type Pass } from "./hook";

export { Renderer } from "./gl";
export { ShaderError } from "./hook";

type File = { url: string; defines?: Record<string, string> };

/** The files of each preset, in the order mpv would load them. Anime4K's modes as its README lists them. */
export const FILES: Record<PresetId, File[]> = {
  "a4k-a": [clamp, restoreM, upM, down2, down4, upS].map((url) => ({ url })),
  "a4k-b": [clamp, restoreSoftM, upM, down2, down4, upS].map((url) => ({ url })),
  "a4k-c": [clamp, upDenoiseM, down2, down4, upS].map((url) => ({ url })),
  "a4k-a-light": [clamp, restoreS, upS, down2, down4, upS].map((url) => ({ url })),
  "a4k-lines": [darken, thin].map((url) => ({ url })),
  fsr: [{ url: fsr }],
  cas: [{ url: cas, defines: { SHARPNESS: "0.4" } }],
  "cas-strong": [{ url: cas, defines: { SHARPNESS: "0.8" } }],
  deband: [{ url: deband }],
  "deband-fsr": [{ url: deband }, { url: fsr }],
};

const texts = new Map<string, Promise<string>>();

function text(url: string): Promise<string> {
  let t = texts.get(url);
  if (!t) {
    t = fetch(url, { credentials: "same-origin" }).then((r) => {
      if (!r.ok) throw new ShaderError("the shader files did not load");
      return r.text();
    });
    // A failed load is tried again next time.
    t.catch(() => texts.delete(url));
    texts.set(url, t);
  }
  return t;
}

/** Every pass of a preset, in order. */
export async function loadPreset(id: PresetId): Promise<Pass[]> {
  const files = FILES[id];
  if (!files) throw new ShaderError("no such shader");
  const sources = await Promise.all(files.map((f) => text(f.url)));
  return files.flatMap((f, i) => parseHooks(sources[i] ?? "", f.defines));
}
