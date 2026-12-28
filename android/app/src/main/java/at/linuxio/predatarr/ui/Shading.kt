package at.linuxio.predatarr.ui

import android.content.Context
import android.graphics.SurfaceTexture
import android.opengl.GLES11Ext
import android.opengl.GLES30.*
import android.opengl.GLSurfaceView
import android.view.Surface
import at.linuxio.predatarr.data.Extent
import at.linuxio.predatarr.data.Pass
import at.linuxio.predatarr.data.Preset
import at.linuxio.predatarr.data.ShaderError
import at.linuxio.predatarr.data.ShaderPlan
import at.linuxio.predatarr.data.fragment
import at.linuxio.predatarr.data.parseHooks
import at.linuxio.predatarr.data.plan
import javax.microedition.khronos.egl.EGLConfig
import javax.microedition.khronos.opengles.GL10

private const val VERTEX = """#version 300 es
out vec2 v_pos;
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  v_pos = p;
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
"""

/** Takes over what the decoder has drawn, with the upper edge of the picture at 0. */
private const val TAKE = """#version 300 es
#extension GL_OES_EGL_image_external_essl3 : require
precision highp float;
in vec2 v_pos;
out vec4 o_color;
uniform samplerExternalOES image;
uniform mat4 turn;
void main() { o_color = vec4(texture(image, (turn * vec4(v_pos.x, 1.0 - v_pos.y, 0.0, 1.0)).xy).rgb, 1.0); }
"""

private const val SHOW = """#version 300 es
precision highp float;
in vec2 v_pos;
out vec4 o_color;
uniform highp sampler2D image;
uniform vec2 spread;
void main() {
  vec2 p = vec2(v_pos.x, 1.0 - v_pos.y);
  vec3 c = texture(image, p + vec2(-spread.x, -spread.y)).rgb + texture(image, p + vec2(spread.x, -spread.y)).rgb
    + texture(image, p + vec2(-spread.x, spread.y)).rgb + texture(image, p + spread).rgb;
  o_color = vec4(clamp(c * 0.25, 0.0, 1.0), 1.0);
}
"""

/**
 * A picture on which the player draws, and which draws it again through a [preset]. [onReady] gets what the player shall draw on,
 * [onFail] the reason why it does not work on this phone.
 */
class ShadedView(context: Context, private val preset: Preset, private val onReady: (Surface) -> Unit, private val onFail: (String) -> Unit) : GLSurfaceView(context) {
    /** How large the film is. Nothing is drawn before that is known. */
    @Volatile var film: Extent? = null
        set(value) { field = value; requestRender() }

    init {
        setEGLContextClientVersion(3)
        preserveEGLContextOnPause = true
        setRenderer(Drawing())
        renderMode = RENDERMODE_WHEN_DIRTY
    }

    private inner class Drawing : Renderer {
        private var passes = emptyList<Pass>()
        private var programs = emptyList<Program>()
        private lateinit var take: Program
        private lateinit var show: Program
        private var coming = 0
        private var taken = Texture(0, 0, Extent(0, 0))
        private var texture: SurfaceTexture? = null
        private var slots = emptyList<Texture>()
        private var current: ShaderPlan? = null
        private var film = Extent(0, 0)
        private var screen = Extent(1, 1)
        private var frames = 0
        private var failed = false
        private val turn = FloatArray(16)

        /** A driver or a shader that fails ends the shader, never the film. */
        private fun careful(work: () -> Unit) {
            if (failed) return
            try { work() } catch (e: Exception) {
                failed = true
                val why = (e as? ShaderError)?.message ?: "it could not start"
                post { onFail(why) }
            }
        }

        override fun onSurfaceCreated(gl: GL10?, config: EGLConfig?) = careful {
            slots = emptyList()
            current = null
            taken = Texture(0, 0, Extent(0, 0))
            passes = preset.files.flatMap { file -> parseHooks(context.assets.open("shaders/$file.glsl").bufferedReader().use { it.readText() }, preset.defines) }
            take = Program(TAKE, "the picture")
            show = Program(SHOW, "the screen")
            // all at once: the film would stutter if they were made while it plays
            programs = passes.map { Program(fragment(it), it.desc.ifEmpty { "a pass" }) }
            coming = IntArray(1).also { glGenTextures(1, it, 0) }[0]
            glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, coming)
            glTexParameteri(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, GL_TEXTURE_MIN_FILTER, GL_LINEAR)
            glTexParameteri(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, GL_TEXTURE_MAG_FILTER, GL_LINEAR)
            texture?.release()
            val next = SurfaceTexture(coming).apply { setOnFrameAvailableListener { requestRender() } }
            texture = next
            post { onReady(Surface(next)) }
        }

        override fun onSurfaceChanged(gl: GL10?, width: Int, height: Int) { screen = Extent(width.coerceAtLeast(1), height.coerceAtLeast(1)) }

        override fun onDrawFrame(gl: GL10?) = careful {
            val source = texture ?: return@careful
            source.updateTexImage()
            source.getTransformMatrix(turn)
            val size = this@ShadedView.film ?: return@careful glClear(GL_COLOR_BUFFER_BIT)
            if (size != film || current == null || slots.isEmpty() && current!!.slots.isNotEmpty() || lastScreen != screen) arrange(size)
            val steps = current!!
            taken.draw(take) {
                glActiveTexture(GL_TEXTURE0)
                glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, coming)
                glUniform1i(it["image"], 0)
                glUniformMatrix4fv(it["turn"], 1, false, turn, 0)
            }
            frames = (frames + 1) and 0xffffff
            for (step in steps.steps) slots[step.slot].draw(programs[step.pass]) { program ->
                step.inputs.forEachIndexed { unit, input ->
                    glActiveTexture(GL_TEXTURE0 + unit)
                    glBindTexture(GL_TEXTURE_2D, of(input.slot))
                    glUniform1i(program["${input.name}_raw"], unit)
                    glUniform2f(program["${input.name}_size"], input.size.w.toFloat(), input.size.h.toFloat())
                    glUniform2f(program["${input.name}_pt"], 1f / input.size.w, 1f / input.size.h)
                }
                glUniform1i(program["frame"], frames)
                glUniform1f(program["random"], Math.random().toFloat())
                glUniform2f(program["input_size"], size.w.toFloat(), size.h.toFloat())
                glUniform2f(program["target_size"], screen.w.toFloat(), screen.h.toFloat())
            }
            glBindFramebuffer(GL_FRAMEBUFFER, 0)
            glViewport(0, 0, screen.w, screen.h)
            glUseProgram(show.id)
            glActiveTexture(GL_TEXTURE0)
            glBindTexture(GL_TEXTURE_2D, of(steps.last))
            glUniform1i(show["image"], 0)
            val large = steps.lastSize.w > screen.w * 1.01 || steps.lastSize.h > screen.h * 1.01
            glUniform2f(show["spread"], if (large) 0.25f / screen.w else 0f, if (large) 0.25f / screen.h else 0f)
            glDrawArrays(GL_TRIANGLES, 0, 3)
        }

        private var lastScreen = Extent(0, 0)
        private fun of(slot: Int) = if (slot == ShaderPlan.FILM) taken.id else slots[slot].id

        private fun arrange(size: Extent) {
            val next = plan(passes, size, screen)
            // half a gigabyte is more than a phone gives to one app
            if (next.slots.sumOf { it.w.toLong() * it.h * 8 } > 512L * 1024 * 1024) throw ShaderError("the shader needs too much memory")
            slots.forEach(Texture::free)
            taken.free()
            taken = texture(size, GL_RGBA8, GL_UNSIGNED_BYTE)
            slots = next.slots.map { texture(it, GL_RGBA16F, GL_HALF_FLOAT) }
            current = next
            film = size
            lastScreen = screen
        }
    }

    private class Texture(val id: Int, val target: Int, val size: Extent) {
        fun free() { if (id != 0) { glDeleteTextures(1, intArrayOf(id), 0); glDeleteFramebuffers(1, intArrayOf(target), 0) } }
        fun draw(by: Program, set: (Program) -> Unit) {
            glBindFramebuffer(GL_FRAMEBUFFER, target)
            glViewport(0, 0, size.w, size.h)
            glUseProgram(by.id)
            set(by)
            glDrawArrays(GL_TRIANGLES, 0, 3)
        }
    }

    private fun texture(size: Extent, form: Int, kind: Int): Texture {
        val id = IntArray(1).also { glGenTextures(1, it, 0) }[0]
        glBindTexture(GL_TEXTURE_2D, id)
        for (side in listOf(GL_TEXTURE_MIN_FILTER, GL_TEXTURE_MAG_FILTER)) glTexParameteri(GL_TEXTURE_2D, side, GL_LINEAR)
        for (side in listOf(GL_TEXTURE_WRAP_S, GL_TEXTURE_WRAP_T)) glTexParameteri(GL_TEXTURE_2D, side, GL_CLAMP_TO_EDGE)
        glTexImage2D(GL_TEXTURE_2D, 0, form, size.w, size.h, 0, GL_RGBA, kind, null)
        val target = IntArray(1).also { glGenFramebuffers(1, it, 0) }[0]
        glBindFramebuffer(GL_FRAMEBUFFER, target)
        glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, id, 0)
        if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE) throw ShaderError("this phone's graphics cannot draw the pictures between")
        return Texture(id, target, size)
    }

    private class Program(source: String, what: String) {
        val id: Int = glCreateProgram()
        private val places = mutableMapOf<String, Int>()
        operator fun get(name: String): Int = places.getOrPut(name) { glGetUniformLocation(id, name) }

        init {
            val both = listOf(GL_VERTEX_SHADER to VERTEX, GL_FRAGMENT_SHADER to source).map { (kind, text) ->
                glCreateShader(kind).also {
                    glShaderSource(it, text)
                    glCompileShader(it)
                    val well = IntArray(1)
                    glGetShaderiv(it, GL_COMPILE_STATUS, well, 0)
                    if (well[0] == 0) throw ShaderError("$what does not compile on this phone")
                    glAttachShader(id, it)
                }
            }
            glLinkProgram(id)
            val well = IntArray(1)
            glGetProgramiv(id, GL_LINK_STATUS, well, 0)
            both.forEach(::glDeleteShader)
            if (well[0] == 0) throw ShaderError("$what does not link on this phone")
        }
    }
}
