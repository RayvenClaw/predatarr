/**
 * Runs planned mpv passes on the GPU with WebGL2 (§41.2): the film's frame goes in as a texture,
 * every pass draws into a half-float texture, and the last one is drawn letterboxed onto the canvas.
 * Everything stays in the browser; the server and the stream are untouched.
 */
import { fragment, PRESENT, VERTEX } from "./glsl";
import { ShaderError, type Pass, type Size } from "./hook";
import { plan, SOURCE, type Plan } from "./plan";

/** Most GPU memory the planned textures may take (half-float RGBA is 8 bytes a pixel). */
export const MAX_TEXTURE_BYTES = 1024 * 1024 * 1024;

type Program = {
  program: WebGLProgram;
  uniforms: Map<string, WebGLUniformLocation | null>;
};

export type Frame = {
  source: TexImageSource;
  /** The film's size. */
  native: Size;
  /** Where on the canvas the picture goes, in canvas pixels from the top left. */
  box: { x: number; y: number; w: number; h: number };
};

export class Renderer {
  private readonly gl: WebGL2RenderingContext;
  private readonly programs: (Program | null)[];
  private readonly present: Program;
  private readonly source: WebGLTexture;
  private slots: { texture: WebGLTexture; fbo: WebGLFramebuffer; size: Size }[] = [];
  private current: Plan | null = null;
  private key = "";
  private frameCount = 0;
  private lost = false;

  constructor(
    private readonly canvas: HTMLCanvasElement,
    private readonly passes: readonly Pass[],
  ) {
    const gl = canvas.getContext("webgl2", {
      alpha: false,
      antialias: false,
      depth: false,
      stencil: false,
      premultipliedAlpha: false,
      preserveDrawingBuffer: false,
      powerPreference: "high-performance",
    });
    if (!gl) throw new ShaderError("this browser has no WebGL2");
    if (
      !gl.getExtension("EXT_color_buffer_float") &&
      !gl.getExtension("EXT_color_buffer_half_float")
    )
      throw new ShaderError("this graphics card cannot draw into half-float textures");
    this.gl = gl;
    canvas.addEventListener("webglcontextlost", this.onLost);
    this.source = this.texture();
    this.present = this.compile(PRESENT, "present");
    // Compiled up front: a typo or an unsupported construct fails before the first frame, and the
    // film does not stutter while fifty programs compile mid-play.
    this.programs = passes.map((p) => {
      const names = [...new Set([p.hook, ...p.binds.map((b) => (b === "HOOKED" ? p.hook : b))])];
      return this.compile(fragment(p.body, names, p.hook), p.desc || "a pass");
    });
  }

  private readonly onLost = (e: Event) => {
    e.preventDefault();
    this.lost = true;
  };

  private texture(): WebGLTexture {
    const { gl } = this;
    const t = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, t);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    return t;
  }

  private compile(source: string, what: string): Program {
    const { gl } = this;
    const shader = (type: number, src: string) => {
      const s = gl.createShader(type);
      if (!s) throw new ShaderError("the graphics card refused a shader");
      gl.shaderSource(s, src);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS) && !gl.isContextLost()) {
        // The driver's message is for the console; the viewer gets the pass name.
        console.warn(`shader ${what}: ${gl.getShaderInfoLog(s) ?? ""}`);
        throw new ShaderError(`${what} does not compile here`);
      }
      return s;
    };
    const program = gl.createProgram();
    const vs = shader(gl.VERTEX_SHADER, VERTEX);
    const fs = shader(gl.FRAGMENT_SHADER, source);
    gl.attachShader(program, vs);
    gl.attachShader(program, fs);
    gl.linkProgram(program);
    gl.deleteShader(vs);
    gl.deleteShader(fs);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS) && !gl.isContextLost()) {
      console.warn(`shader ${what}: ${gl.getProgramInfoLog(program) ?? ""}`);
      throw new ShaderError(`${what} does not link here`);
    }
    return { program, uniforms: new Map() };
  }

  private uniform(p: Program, name: string) {
    let at = p.uniforms.get(name);
    if (at === undefined) {
      at = this.gl.getUniformLocation(p.program, name);
      p.uniforms.set(name, at);
    }
    return at;
  }

  /** Plans again (and remakes the textures) only when the film or the picture's size changes. */
  private prepare(native: Size, output: Size): Plan {
    const key = `${native.w}x${native.h}>${output.w}x${output.h}`;
    if (this.current && key === this.key) return this.current;
    const next = plan(this.passes, native, output);
    const bytes = next.slots.reduce((n, s) => n + s.w * s.h * 8, 0);
    if (bytes > MAX_TEXTURE_BYTES) throw new ShaderError("the shader needs too much GPU memory");
    const { gl } = this;
    for (const s of this.slots) {
      gl.deleteTexture(s.texture);
      gl.deleteFramebuffer(s.fbo);
    }
    this.slots = next.slots.map((size) => {
      const texture = this.texture();
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA16F, size.w, size.h, 0, gl.RGBA, gl.HALF_FLOAT, null);
      const fbo = gl.createFramebuffer();
      gl.bindFramebuffer(gl.FRAMEBUFFER, fbo);
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0);
      if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE)
        throw new ShaderError("this graphics card cannot draw into half-float textures");
      return { texture, fbo, size };
    });
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    this.current = next;
    this.key = key;
    return next;
  }

  /** The number of passes that ran for the last frame (0 when only the picture was drawn). */
  get passesRun(): number {
    return this.current?.steps.length ?? 0;
  }

  /** Draws one frame. The canvas's own width and height are the drawing buffer's. */
  draw(frame: Frame) {
    const { gl } = this;
    if (this.lost || gl.isContextLost()) throw new ShaderError("the graphics card was reset");
    const box = {
      x: Math.round(frame.box.x),
      y: Math.round(frame.box.y),
      w: Math.max(1, Math.round(frame.box.w)),
      h: Math.max(1, Math.round(frame.box.h)),
    };
    const p = this.prepare(frame.native, { w: box.w, h: box.h });
    gl.bindTexture(gl.TEXTURE_2D, this.source);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, frame.source);
    const texOf = (slot: number) =>
      slot === SOURCE ? this.source : (this.slots[slot]?.texture ?? null);
    this.frameCount = (this.frameCount + 1) % 0x7fffffff;
    for (const step of p.steps) {
      const prog = this.programs[step.pass];
      const target = this.slots[step.slot];
      if (!prog || !target) continue;
      gl.bindFramebuffer(gl.FRAMEBUFFER, target.fbo);
      gl.viewport(0, 0, step.size.w, step.size.h);
      gl.useProgram(prog.program);
      step.inputs.forEach((input, unit) => {
        gl.activeTexture(gl.TEXTURE0 + unit);
        gl.bindTexture(gl.TEXTURE_2D, texOf(input.slot));
        gl.uniform1i(this.uniform(prog, `${input.name}_raw`), unit);
        gl.uniform2f(this.uniform(prog, `${input.name}_size`), input.size.w, input.size.h);
        gl.uniform2f(this.uniform(prog, `${input.name}_pt`), 1 / input.size.w, 1 / input.size.h);
      });
      gl.uniform1i(this.uniform(prog, "frame"), this.frameCount);
      gl.uniform1f(this.uniform(prog, "random"), Math.random());
      gl.uniform2f(this.uniform(prog, "input_size"), frame.native.w, frame.native.h);
      gl.uniform2f(this.uniform(prog, "target_size"), box.w, box.h);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    }
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.clearColor(0, 0, 0, 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    // WebGL counts rows from the bottom of the canvas.
    gl.viewport(box.x, this.canvas.height - box.y - box.h, box.w, box.h);
    gl.useProgram(this.present.program);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, texOf(p.final.slot));
    gl.uniform1i(this.uniform(this.present, "image"), 0);
    const big = p.final.size.w > box.w * 1.01 || p.final.size.h > box.h * 1.01;
    gl.uniform2f(
      this.uniform(this.present, "spread"),
      big ? 0.25 / box.w : 0,
      big ? 0.25 / box.h : 0,
    );
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  dispose() {
    const { gl } = this;
    this.canvas.removeEventListener("webglcontextlost", this.onLost);
    for (const s of this.slots) {
      gl.deleteTexture(s.texture);
      gl.deleteFramebuffer(s.fbo);
    }
    this.slots = [];
    gl.deleteTexture(this.source);
    for (const p of [...this.programs, this.present]) if (p) gl.deleteProgram(p.program);
    // Frees the GPU memory now instead of whenever the page's garbage is collected.
    gl.getExtension("WEBGL_lose_context")?.loseContext();
  }
}
