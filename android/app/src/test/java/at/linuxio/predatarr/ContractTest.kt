@file:OptIn(ExperimentalSerializationApi::class)

package at.linuxio.predatarr

import at.linuxio.predatarr.data.*
import at.linuxio.predatarr.ui.sections
import at.linuxio.predatarr.ui.settingGroups
import java.io.File
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.descriptors.PrimitiveKind
import kotlinx.serialization.descriptors.SerialDescriptor
import kotlinx.serialization.descriptors.StructureKind
import kotlinx.serialization.descriptors.serialDescriptor
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * Holds what the app sends and reads against the server's own description of its API. A field that is missing from an answer
 * takes its default without a word, so a renamed one would only show as an empty place on a page.
 */
class ContractTest {
    private val api = Json.parseToJsonElement(File("../../web/src/api/openapi.json").readText()).jsonObject
    private val wrong = mutableListOf<String>()

    private inline fun <reified T> reads(path: String, method: String = "get", status: String? = null) = operation(path, method)?.let { op ->
        val answers = op["responses"]!!.jsonObject
        body(answers[status ?: answers.keys.first { it.startsWith("2") }])?.let { walk("$method $path", serialDescriptor<T>(), it, sent = false) } ?: wrong.add("$method $path: no answer")
    }

    private inline fun <reified T> sends(path: String) = operation(path, "post")?.let { op ->
        body(op["requestBody"])?.let { walk("post $path", serialDescriptor<T>(), it, sent = true) } ?: wrong.add("post $path: takes nothing")
    }

    /** The page's questions are part of the contract too. */
    private fun asks(path: String, vararg names: String) = operation(path, "get")?.let { op ->
        val known = op["parameters"]?.jsonArray.orEmpty().map { it.jsonObject.text("name") }
        for (name in names) if (name !in known) wrong += "get $path: no parameter $name"
    }

    private fun operation(path: String, method: String): JsonObject? =
        (api["paths"]!!.jsonObject["/api/v1/$path"]?.jsonObject?.get(method)?.jsonObject).also { if (it == null) wrong += "$method $path is gone" }

    private fun body(of: Any?): JsonObject? = ((of as? JsonObject)?.get("content")?.jsonObject?.get("application/json")?.jsonObject?.get("schema"))?.jsonObject
    private fun JsonObject.text(name: String) = (get(name) as? JsonPrimitive)?.contentOrNull

    /** Follows references, and looks through "this or null". */
    private fun plain(schema: JsonObject): JsonObject {
        schema.text("\$ref")?.let { return plain(api["components"]!!.jsonObject["schemas"]!!.jsonObject[it.substringAfterLast('/')]!!.jsonObject) }
        val choices = (schema["oneOf"] ?: schema["anyOf"])?.jsonArray?.map { it.jsonObject }?.filter { it.text("type") != "null" }.orEmpty()
        return if (choices.size == 1) plain(choices[0]) else schema
    }

    /** All the fields of an object, also when it is put together from several. */
    private fun fields(schema: JsonObject): Pair<Map<String, JsonObject>, Set<String>> {
        val own = schema["properties"]?.jsonObject.orEmpty().mapValues { it.value.jsonObject }
        val must = schema["required"]?.jsonArray.orEmpty().map { it.jsonPrimitive.content }.toSet()
        return schema["allOf"]?.jsonArray.orEmpty().map { fields(plain(it.jsonObject)) }.fold(own to must) { a, b -> a.first + b.first to a.second + b.second }
    }

    private fun walk(at: String, ours: SerialDescriptor, given: JsonObject, sent: Boolean) {
        val theirs = plain(given)
        val types = when (val type = theirs["type"]) {
            is JsonArray -> type.map { it.jsonPrimitive.content }
            is JsonPrimitive -> listOf(type.content)
            else -> emptyList()
        }
        fun of(vararg type: String) { if (types.isNotEmpty() && type.none { it in types }) wrong += "$at is $types, not ${type.toList()}" }
        when (ours.kind) {
            StructureKind.LIST -> { of("array"); theirs["items"]?.let { walk("$at[]", ours.getElementDescriptor(0), it.jsonObject, sent) } }
            StructureKind.MAP -> { of("object"); (theirs["additionalProperties"] as? JsonObject)?.let { walk("$at{}", ours.getElementDescriptor(1), it, sent) } }
            StructureKind.CLASS -> {
                of("object")
                val (known, must) = fields(theirs)
                // an object the description leaves open
                if (known.isEmpty()) return
                val names = (0 until ours.elementsCount).map { i -> wire.configuration.namingStrategy!!.serialNameForJson(ours, i, ours.getElementName(i)) }
                names.forEachIndexed { i, name ->
                    val field = known[name]
                    if (field == null) wrong += "$at.$name is not there" else walk("$at.$name", ours.getElementDescriptor(i), field, sent)
                    if (!sent && field != null && ours.getElementDescriptor(i).let { !it.isNullable && it.kind != kotlinx.serialization.json.JsonElement.serializer().descriptor.kind } && Sample.allows(field)) wrong += "$at.$name may be null"
                    if (!sent && field != null && !ours.isElementOptional(i) && name !in must) wrong += "$at.$name may be missing"
                }
                if (sent) for (name in must - names.toSet()) wrong += "$at.$name must be sent"
            }
            PrimitiveKind.INT, PrimitiveKind.LONG -> of("integer")
            PrimitiveKind.DOUBLE -> of("number", "integer")
            PrimitiveKind.BOOLEAN -> of("boolean")
            PrimitiveKind.STRING -> of("string")
            else -> Unit
        }
    }

    @Test fun `what the app sends and reads is in the server's API`() {
        reads<Health>("health")
        reads<Me>("auth/me")
        sends<Login>("auth/login"); reads<Me>("auth/login", "post", "200"); reads<Challenge>("auth/login", "post", "202")
        sends<SecondStep>("auth/login/2fa"); reads<Me>("auth/login/2fa", "post")
        sends<NewKey>("api-keys"); reads<MadeKey>("api-keys", "post")
        operation("api-keys/{id}", "delete"); operation("auth/logout", "post")

        reads<Status>("system/status"); reads<List<Problem>>("system/problems"); reads<List<Stats>>("stats")
        reads<History>("stats/history"); asks("stats/history", "days")
        reads<List<Instance>>("instances"); reads<Instance>("instances/{id}")

        reads<Page<Item>>("items"); asks("items", "status", "kind", "instance", "q", "sort", "cursor", "limit")
        reads<ItemDetail>("items/{id}")
        sends<ItemActions>("items/actions"); reads<Affected>("items/actions", "post")
        sends<GroupHunt>("items/group-hunt"); reads<GroupHunted>("items/group-hunt", "post")
        reads<List<Hunt>>("hunts"); asks("hunts", "before", "limit", "items")

        reads<List<Action>>("queue/actions"); asks("queue/actions", "state", "before", "before_at", "limit")
        reads<List<Entry>>("queue/entries"); reads<Pending>("queue/pending")
        sends<Decide>("queue/entries/{instance}/{queue_id}/decide")

        for (what in listOf("approve", "dismiss", "undismiss")) operation("queue/actions/{id}/$what", "post")
        for (what in listOf("sync", "hunt", "pause", "resume")) operation("instances/{id}/$what", "post")
        operation("items/{id}/release-check", "post"); operation("items/{id}/release-check/take", "post"); operation("events", "get")
        operation("items/{id}/poster", "get"); operation("library/{id}/images/{cover}", "get"); operation("discovery/candidates/{id}/cover", "get")

        reads<Shelf>("library"); asks("library", "media", "files", "instance", "q", "sort", "offset", "limit")
        reads<TitleDetail>("library/{id}")
        reads<Lookup>("lookup"); asks("lookup", "term", "kind")
        reads<Options>("discovery/sonarr/{id}/options"); reads<Options>("discovery/radarr/{id}/options")
        sends<NewTitle>("lookup/add"); reads<Added>("lookup/add", "post")

        reads<Page<Candidate>>("discovery/candidates"); asks("discovery/candidates", "state", "cursor", "limit")

        

        assertEquals("", wrong.joinToString("\n"))
    }

    /** The types that scripts/wire.py has written, in case the API changed after it ran. */
    @Test fun `the written types are as the server describes them`() {
        val schemas = api["components"]!!.jsonObject["schemas"]!!.jsonObject
        for ((name, ours) in generated) schemas[name]?.let { walk(name, ours, it.jsonObject, sent = false) } ?: wrong.add("$name is gone")
        assertEquals("", wrong.joinToString("\n"))
    }

    /** The table of settings is copied from the web interface: a new setting must not be forgotten here. */
    @Test fun `every setting of an instance can be changed in the app`() {
        fun fields(name: String) = api["components"]!!.jsonObject["schemas"]!!.jsonObject[name]!!.jsonObject["properties"]!!.jsonObject.keys
        val shown = (settingGroups.flatMap { it.all }.map { it.key } + sections.mapNotNull { it.key }).toSet()
        assertEquals(emptySet<String>(), shown - fields("InstanceSettings"))
        assertEquals(emptySet<String>(), fields("InstanceSettings") - shown)
    }

    @Test fun `an answer with nothing in it that may be left out can be read`() {
        fun text(path: String) = Sample.answer("GET", path, true)!!.second!!
        wire.decodeFromString<ItemDetail>(text("/items/1"))
        wire.decodeFromString<TitleDetail>(text("/library/1"))
        wire.decodeFromString<List<Instance>>(text("/instances"))
    }
}
