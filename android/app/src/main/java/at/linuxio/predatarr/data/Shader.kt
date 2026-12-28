package at.linuxio.predatarr.data

import java.io.IOException
import kotlin.math.roundToInt

// Picture shaders in the form mpv has for them, as the web interface runs them too (web/src/pages/watch/shaders).
// What is not understood is refused by name, so that a shader never runs half understood.

class ShaderError(message: String) : IOException(message)

/** One pass over the picture. Its sizes and its condition are sums in reverse Polish notation. */
class Pass(val hook: String) {
    var desc = ""
    val binds = mutableListOf<String>()
    var save: String? = null
    var width: String? = null
    var height: String? = null
    var `when`: String? = null
    var body = ""
}

data class Extent(val w: Int, val h: Int)

private val stages = listOf("MAIN", "PREKERNEL")
private val name = Regex("[A-Za-z_][A-Za-z0-9_]{0,63}")
private val directive = Regex("^//!([A-Z]+)\\s*(.*)$")

fun parseHooks(source: String, defines: Map<String, String> = emptyMap()): List<Pass> {
    val passes = mutableListOf<Pass>()
    var header = mutableListOf<Pair<String, String>>()
    val body = StringBuilder()
    fun close() {
        if (header.isEmpty()) return
        val hooks = header.filter { it.first == "HOOK" }.map { it.second }
        if (hooks.size != 1) throw ShaderError("a pass needs one hook")
        if (hooks[0] !in stages) throw ShaderError("hook point ${hooks[0].take(32)} is not supported")
        passes += Pass(hooks[0]).apply {
            for ((key, value) in header) when (key) {
                "DESC" -> desc = value.take(200)
                "BIND" -> if (!name.matches(value)) throw ShaderError("bad texture name") else if (value !in binds) binds += value
                "SAVE" -> if (!name.matches(value)) throw ShaderError("bad texture name") else save = value
                "WIDTH" -> width = value
                "HEIGHT" -> height = value
                "WHEN" -> `when` = value
                // COMPONENTS only says how many channels are kept; every texture here has four
                "HOOK", "COMPONENTS" -> Unit
                else -> throw ShaderError("//!$key is not supported")
            }
            this.body = defines.entries.joinToString("") { "#define ${it.key} ${it.value}\n" } + body
            if (!Regex("\\bvec4\\s+hook\\s*\\(\\s*\\)").containsMatchIn(this.body)) throw ShaderError("a pass without hook()")
        }
        header = mutableListOf()
        body.clear()
    }
    for (line in source.lines()) {
        val found = directive.find(line.trim())
        if (found != null) {
            if (body.isNotEmpty()) close()
            header += found.groupValues[1] to found.groupValues[2].trim()
        } else if (header.isNotEmpty()) body.append(line).append('\n')
    }
    close()
    if (passes.isEmpty()) throw ShaderError("no passes")
    return passes
}

/** Works out a sum such as `OUTPUT.w MAIN.w 2 * <`. */
fun rpn(sum: String, size: (String) -> Extent?): Double {
    val stack = ArrayDeque<Double>()
    fun pop() = stack.removeLastOrNull() ?: throw ShaderError("a sum with too little in it")
    for (word in sum.trim().split(Regex("\\s+"))) {
        val number = word.toDoubleOrNull()
        when {
            number != null -> stack += number
            '.' in word -> { val of = size(word.substringBefore('.')) ?: throw ShaderError("no texture ${word.substringBefore('.').take(32)}"); stack += (if (word.endsWith(".w")) of.w else of.h).toDouble() }
            word == "!" -> stack += if (pop() == 0.0) 1.0 else 0.0
            else -> {
                val b = pop()
                val a = pop()
                stack += when (word) { "+" -> a + b; "-" -> a - b; "*" -> a * b; "/" -> a / b; "%" -> a % b; ">" -> if (a > b) 1.0 else 0.0; "<" -> if (a < b) 1.0 else 0.0; "=" -> if (a == b) 1.0 else 0.0; else -> throw ShaderError("bad term ${word.take(32)}") }
            }
        }
    }
    return stack.singleOrNull()?.takeIf { it.isFinite() } ?: throw ShaderError("a sum without one result")
}

/** What a step reads: the texture in [slot], or the film's own picture. */
class Input(val name: String, val slot: Int, val size: Extent)
class Step(val pass: Int, val inputs: List<Input>, val slot: Int, val size: Extent)
class ShaderPlan(val steps: List<Step>, val slots: List<Extent>, val last: Int, val lastSize: Extent) {
    companion object { const val FILM = -1 }
}

private class Made(val size: Extent, var lastUse: Int, var slot: Int = ShaderPlan.FILM)

/** Which passes run for a film and a screen of these sizes, and into which textures. One is used again as soon as nobody reads it any more. */
fun plan(passes: List<Pass>, film: Extent, screen: Extent): ShaderPlan {
    val made = mutableListOf(Made(film, -1))
    val names = mutableMapOf("NATIVE" to 0, "MAIN" to 0)
    class Draft(val pass: Int, val reads: List<Pair<String, Int>>, val out: Int)
    val drafts = mutableListOf<Draft>()
    for (stage in stages) {
        names[stage] = names.getValue("MAIN")
        for ((index, p) in passes.withIndex()) {
            if (p.hook != stage) continue
            fun real(n: String) = if (n == "HOOKED") stage else n
            fun size(n: String) = if (n == "OUTPUT") screen else names[real(n)]?.let { made[it].size }
            val wanted = (listOf(stage) + p.binds.map(::real)).distinct()
            if (wanted.any { it !in names }) continue
            val asked = p.`when`
            if (asked != null && try { rpn(asked, ::size) == 0.0 } catch (_: ShaderError) { true }) continue
            val hooked = made[names.getValue(stage)].size
            val out = Extent(p.width?.let { rpn(it, ::size).roundToInt() } ?: hooked.w, p.height?.let { rpn(it, ::size).roundToInt() } ?: hooked.h)
            if (out.w !in 1..8192 || out.h !in 1..8192) throw ShaderError("${p.desc.ifEmpty { "a pass" }} wants a ${out.w}x${out.h} texture")
            val reads = wanted.map { it to names.getValue(it) }
            for ((_, at) in reads) made[at].lastUse = drafts.size
            made += Made(out, drafts.size)
            drafts += Draft(index, reads, made.lastIndex)
            names[p.save?.let(::real) ?: stage] = made.lastIndex
        }
        names["MAIN"] = names.getValue(stage)
    }
    val last = made[names.getValue("MAIN")].apply { lastUse = Int.MAX_VALUE }
    val slots = mutableListOf<Extent>()
    val holder = mutableListOf<Made?>()
    val steps = drafts.mapIndexed { i, d ->
        for (at in holder.indices) if ((holder[at]?.lastUse ?: 0) < i) holder[at] = null
        val out = made[d.out]
        var slot = holder.indices.firstOrNull { holder[it] == null && slots[it] == out.size } ?: -1
        if (slot < 0) { slot = slots.size; slots += out.size; holder += null }
        holder[slot] = out
        out.slot = slot
        Step(d.pass, d.reads.map { (n, at) -> Input(n, made[at].slot, made[at].size) }, slot, out.size)
    }
    return ShaderPlan(steps, slots, last.slot, last.size)
}

/** The program around a pass: the names mpv gives to every texture it reads. */
fun fragment(pass: Pass): String {
    val names = (listOf(pass.hook) + pass.binds.map { if (it == "HOOKED") pass.hook else it }).distinct()
    return buildString {
        append("#version 300 es\nprecision highp float;\nprecision highp int;\nin vec2 v_pos;\nout vec4 o_color;\nuniform int frame;\nuniform float random;\nuniform vec2 input_size;\nuniform vec2 target_size;\n#define tex_offset vec2(0.0)\n")
        for (n in names) append(
            "uniform highp sampler2D ${n}_raw;\nuniform vec2 ${n}_size;\nuniform vec2 ${n}_pt;\n#define ${n}_pos v_pos\n#define ${n}_mul 1.0\n#define ${n}_rot mat2(1.0, 0.0, 0.0, 1.0)\n#define ${n}_off vec2(0.0)\n" +
                "#define ${n}_tex(pos) texture(${n}_raw, (pos))\n#define ${n}_texOff(off) ${n}_tex(v_pos + ${n}_pt * vec2(off))\n",
        )
        for (s in listOf("raw", "pos", "size", "pt", "mul", "rot", "off", "tex", "texOff")) append("#define HOOKED_$s ${pass.hook}_$s\n")
        append("#line 1\n${pass.body}\nvoid main() { o_color = hook(); }\n")
    }
}

/** What somebody can choose, for which kind of video, and the files of each in the order mpv would load them. */
class Preset(val id: String, val name: String, val kind: String, val hint: String, vararg val files: String, val defines: Map<String, String> = emptyMap())

private const val A = "anime4k/Anime4K_"
val presets = listOf(
    Preset("a4k-a", "Anime4K A", "Anime", "From 1080p: removes blur, ringing and aliasing, then upscales", "${A}Clamp_Highlights", "${A}Restore_CNN_M", "${A}Upscale_CNN_x2_M", "${A}AutoDownscalePre_x2", "${A}AutoDownscalePre_x4", "${A}Upscale_CNN_x2_S"),
    Preset("a4k-b", "Anime4K B", "Anime", "From 720p or soft sources: a gentler restore, then upscales", "${A}Clamp_Highlights", "${A}Restore_CNN_Soft_M", "${A}Upscale_CNN_x2_M", "${A}AutoDownscalePre_x2", "${A}AutoDownscalePre_x4", "${A}Upscale_CNN_x2_S"),
    Preset("a4k-c", "Anime4K C", "Anime", "Clean or grainy sources: upscales and denoises, no restore", "${A}Clamp_Highlights", "${A}Upscale_Denoise_CNN_x2_M", "${A}AutoDownscalePre_x2", "${A}AutoDownscalePre_x4", "${A}Upscale_CNN_x2_S"),
    Preset("a4k-a-light", "Anime4K A (light)", "Anime", "Mode A with small networks, best for phones", "${A}Clamp_Highlights", "${A}Restore_CNN_S", "${A}Upscale_CNN_x2_S", "${A}AutoDownscalePre_x2", "${A}AutoDownscalePre_x4", "${A}Upscale_CNN_x2_S"),
    Preset("a4k-lines", "Anime4K lines", "Anime", "Darker, thinner line art", "${A}Darken_Fast", "${A}Thin_Fast"),
    Preset("fsr", "FSR 1.0", "Films and series", "Sharper upscaling for 720p and 1080p on a bigger screen", "fsr"),
    Preset("cas", "Sharpen", "Films and series", "Detail softened by compression", "cas", defines = mapOf("SHARPNESS" to "0.4")),
    Preset("cas-strong", "Sharpen (strong)", "Films and series", "More of it", "cas", defines = mapOf("SHARPNESS" to "0.8")),
    Preset("deband-fsr", "Deband + FSR 1.0", "Films and series", "Low-bitrate films on a bigger screen", "deband", "fsr"),
    Preset("deband", "Deband", "Any video", "Smooths colour bands in skies and dark scenes", "deband"),
)
