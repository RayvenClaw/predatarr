package at.linuxio.predatarr

import java.io.File
import kotlinx.serialization.json.*

/**
 * Answers made from the server's own description of its API, web/src/api/openapi.json, for the pages that need no invented
 * titles. It also says what is wrong with a question, so that no test passes with one the server would refuse.
 */
object Sample {
    private val api = Json.parseToJsonElement(File("../../web/src/api/openapi.json").readText()).jsonObject
    private val schemas = api["components"]!!.jsonObject["schemas"]!!.jsonObject
    private class Way(val method: String, val pattern: Regex, val holes: Int, val op: JsonObject)
    private val ways = api["paths"]!!.jsonObject.flatMap { (path, methods) ->
        val pattern = Regex(path.removePrefix("/api/v1").split(Regex("\\{[^}]+\\}")).joinToString("[^/]+") { Regex.escape(it) })
        methods.jsonObject.map { (method, op) -> Way(method.uppercase(), pattern, path.count { it == '{' }, op.jsonObject) }
    }.sortedBy { it.holes }

    private fun way(method: String, path: String) = ways.firstOrNull { it.method == method && it.pattern.matches(path) }
    private fun JsonObject.text(name: String) = (get(name) as? JsonPrimitive)?.contentOrNull
    private fun schema(of: JsonElement?): JsonObject? = ((of as? JsonObject)?.get("content") as? JsonObject)?.get("application/json")?.jsonObject?.get("schema")?.jsonObject
    private fun named(schema: JsonObject): JsonObject = schema.text("\$ref")?.let { named(schemas[it.substringAfterLast('/')]!!.jsonObject) } ?: schema
    private fun choices(schema: JsonObject) = (schema["oneOf"] ?: schema["anyOf"])?.jsonArray?.map { it.jsonObject }
    private fun types(schema: JsonObject) = when (val type = schema["type"]) { is JsonArray -> type.map { it.jsonPrimitive.content }; is JsonPrimitive -> listOf(type.content); else -> emptyList() }
    /** Whether null fits it. */
    fun allows(given: JsonObject): Boolean = named(given).let { schema ->  "null" in types(schema) || types(schema).isEmpty() && choices(schema) == null && "allOf" !in schema || choices(schema)?.any { allows(it) } == true }
    private fun fields(schema: JsonObject): Pair<Map<String, JsonObject>, Set<String>> {
        val own = schema["properties"]?.jsonObject.orEmpty().mapValues { it.value.jsonObject }
        val must = schema["required"]?.jsonArray.orEmpty().map { it.jsonPrimitive.content }.toSet()
        return schema["allOf"]?.jsonArray.orEmpty().map { fields(named(it.jsonObject)) }.fold(own to must) { a, b -> a.first + b.first to a.second + b.second }
    }

    /** The status and body of an answer; with [bare], only what must be there. Null if there is no such way, or it is not JSON. */
    fun answer(method: String, path: String, bare: Boolean): Pair<Int, String?>? {
        val (status, answer) = way(method, path)?.op?.get("responses")?.jsonObject?.entries?.firstOrNull { it.key.startsWith("2") } ?: return null
        val schema = schema(answer) ?: return if ((answer as JsonObject)["content"] == null) status.toInt() to null else null
        return status.toInt() to make(schema, "", bare, 0, 0).toString().replace(Regex("\"kind\":\"sonarr( \\d)?\""), "\"kind\":\"${kind(path)}\"")
    }

    /** Kinds whose description names them only in words. */
    private fun kind(path: String) = if ("download-clients" in path) "sabnzbd" else if ("media-servers" in path) "jellyfin" else if ("notifications" in path) "ntfy" else if ("proxies" in path) "socks5h" else "sonarr"

    private val words = mapOf("kind" to "sonarr", "media" to "episode", "role" to "admin", "title" to "The Lighthouse Keepers", "name" to "The Glass Harbour", "lang" to "deu", "code" to "deu", "language" to "deu", "protocol" to "usenet", "cron" to "17 3 * * *", "severity" to "warn", "level" to "warn", "phase" to "failed")

    private fun make(given: JsonObject, name: String, bare: Boolean, depth: Int, at: Int): JsonElement {
        val schema = named(given)
        // the first folder lies in none, the next in that one
        if (name in setOf("parent_id", "folder_id") && at == 0) return JsonNull
        choices(schema)?.let { all -> return make(all.map(::named).firstOrNull { types(it) != listOf("null") } ?: return JsonNull, name, bare, depth, at) }
        schema["enum"]?.jsonArray?.let { all -> return all[at % all.size] }
        val time = name.endsWith("_at") || name in setOf("at", "published", "air_date", "until")
        return when (types(schema).firstOrNull { it != "null" }) {
            "array" -> buildJsonArray { if (!bare && depth < 7) for (i in 0 until maxOf(2, schema.text("minItems")?.toInt() ?: 0)) add(make(schema["items"]!!.jsonObject, name.removeSuffix("s"), false, depth + 1, i)) }
            "integer" -> JsonPrimitive(if (name == "parent_id" || name == "folder_id") at.toLong() else if (time) Example.NOW - 3600 * (at + 1) else if (name == "ts" || name.endsWith("_ms") && "at" in name) Example.NOW * 1000 else if (name.endsWith("id") || name == "seq") at + 1L else if ("bytes" in name || "size" in name) 3_221_225_472L * (at + 1) else 3L + at)
            "number" -> JsonPrimitive(0.5 + at)
            "boolean" -> JsonPrimitive(!bare && at % 2 == 0)
            "string" -> JsonPrimitive(when { "url" in name -> "https://example.org/$at"; "date" in name || name == "day" -> "2026-12-${20 + at}"; name == "qr" -> "0110"; else -> words[name] ?: name.ifEmpty { "text" } + if (at > 0) " ${at + 1}" else "" })
            else -> {
                val (known, must) = fields(schema)
                buildJsonObject {
                    for ((key, field) in known) if (key in must || !bare && depth < 7) put(key, if (bare && allows(field)) JsonNull else make(field, key, bare, depth + 1, at))
                    val more = schema["additionalProperties"] as? JsonObject
                    if (more != null && !bare) for (i in 0..1) put(listOf("deu", "eng")[i], make(more, name, false, depth + 1, i))
                }
            }
        }
    }

    /** What the server would not take. */
    fun wrong(method: String, path: String, query: Set<String>, body: String): List<String> {
        val op = way(method, path)?.op ?: return listOf("$method $path is not there")
        val known = op["parameters"]?.jsonArray.orEmpty().mapNotNull { it.jsonObject.text("name") }
        val faults = (query - known.toSet()).map { "$method $path: no parameter $it" }.toMutableList()
        val schema = schema(op["requestBody"])
        if (schema == null) { if (body.isNotEmpty() && op["requestBody"] == null) faults += "$method $path takes no body, but was sent $body" }
        else if (body.isEmpty()) { if (op["requestBody"]!!.jsonObject["required"]?.jsonPrimitive?.booleanOrNull == true) faults += "$method $path needs a body" }
        else hold("$method $path", schema, Json.parseToJsonElement(body), faults)
        return faults
    }

    private fun hold(at: String, given: JsonObject, sent: JsonElement, faults: MutableList<String>) {
        val schema = named(given)
        if (sent is JsonNull) { if (!allows(schema)) faults += "$at may not be null"; return }
        choices(schema)?.let { all ->
            val tries = all.filter { types(named(it)) != listOf("null") }.map { one -> mutableListOf<String>().also { hold(at, one, sent, it) } }
            if (tries.isNotEmpty() && tries.none { it.isEmpty() }) faults += tries.minBy { it.size }
            return
        }
        schema["enum"]?.jsonArray?.let { if (sent !in it) faults += "$at may not be $sent"; return }
        val types = types(schema)
        fun of(vararg type: String): Boolean { val fits = types.isEmpty() || type.any { it in types }; if (!fits) faults += "$at is $types, not $sent"; return fits }
        when (sent) {
            is JsonArray -> if (of("array")) schema["items"]?.jsonObject?.let { item -> sent.forEachIndexed { i, one -> hold("$at[$i]", item, one, faults) } }
            is JsonObject -> if (of("object")) {
                val (known, must) = fields(schema)
                val more = schema["additionalProperties"] as? JsonObject
                for ((key, value) in sent) { val field = known[key] ?: more; if (field != null) hold("$at.$key", field, value, faults) else if (known.isNotEmpty()) faults += "$at.$key is not there" }
                for (key in must - sent.keys) faults += "$at.$key must be sent"
            }
            is JsonPrimitive -> if (sent.isString) of("string") else if (sent.booleanOrNull != null) of("boolean") else if (sent.longOrNull != null) of("integer", "number") else of("number")
        }
    }
}
