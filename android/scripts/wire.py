#!/usr/bin/env python3
"""Writes the app's types from the server's description of its API: python3 android/scripts/wire.py

Only what the app names is written. ContractTest holds the result against web/src/api/openapi.json and says when to run it again.
"""
import json
import pathlib
import re

ANDROID = pathlib.Path(__file__).resolve().parent.parent
SOURCE = ANDROID / "app/src/main/java/at/linuxio/predatarr"
OUT = SOURCE / "data/gen/Types.kt"
LIST = ANDROID / "app/src/test/java/at/linuxio/predatarr/Generated.kt"
HEAD = "// Written by android/scripts/wire.py from web/src/api/openapi.json. Do not edit.\n"

schemas = json.loads((ANDROID / "../web/src/api/openapi.json").read_text())["components"]["schemas"]
WORDS = {"class", "object", "in", "is", "val", "var", "fun", "when", "interface"}


def name_of(ref):
    return ref["$ref"].rsplit("/", 1)[1]


def fields(schema):
    """All the fields, also of a schema that is put together from several."""
    found = {k: (v, k in schema.get("required", [])) for k, v in schema.get("properties", {}).items()}
    for part in schema.get("allOf", []):
        found.update(fields(schemas[name_of(part)] if "$ref" in part else part))
    return found


def is_class(name):
    schema = schemas[name]
    return bool(fields(schema)) and not schema.get("oneOf") and not schema.get("anyOf")


def kind(schema):
    """The type, its default, whether it may be null, and the classes it needs."""
    if "$ref" in schema:
        name = name_of(schema)
        if is_class(name):
            return name, None, False, {name}
        return kind(schemas[name])
    for choice in ("oneOf", "anyOf"):
        if choice in schema:
            some = [s for s in schema[choice] if s.get("type") != "null"]
            if len(some) == 1:
                t, d, _, needs = kind(some[0])
                return t, d, len(some) < len(schema[choice]), needs
            return "JsonElement", "JsonNull", False, set()
    if len(schema.get("allOf", [])) == 1:
        return kind(schema["allOf"][0])
    types = schema.get("type")
    types = types if isinstance(types, list) else [types]
    null = "null" in types
    types = [t for t in types if t != "null"]
    if types == ["string"]:
        return "String", '""', null, set()
    if types == ["boolean"]:
        return "Boolean", "false", null, set()
    if types == ["integer"]:
        return "Long", "0", null, set()
    if types == ["number"]:
        return "Double", "0.0", null, set()
    if types == ["array"]:
        t, _, inner, needs = kind(schema.get("items", {}))
        return f"List<{t}{'?' if inner else ''}>", "emptyList()", null, needs
    if types == ["object"] and isinstance(schema.get("additionalProperties"), dict):
        t, _, inner, needs = kind(schema["additionalProperties"])
        return f"Map<String, {t}{'?' if inner else ''}>", "emptyMap()", null, needs
    return "JsonElement", "JsonNull", False, set()


def camel(name):
    out = re.sub(r"_([a-z0-9])", lambda m: m[1].upper(), name)
    return f"`{out}`" if out in WORDS else out


def snake(name):
    return re.sub(r"(?<!^)([A-Z])", lambda m: "_" + m[1].lower(), name.strip("`"))


text = "\n".join(p.read_text() for p in SOURCE.rglob("*.kt") if p != OUT and "data.gen" in p.read_text())
wanted = {n for n in schemas if is_class(n) and re.search(rf"\b{n}\b", text)}
todo, chosen, code = sorted(wanted), set(), {}
while todo:
    name = todo.pop()
    if name in chosen:
        continue
    chosen.add(name)
    lines = []
    for field, (schema, must) in sorted(fields(schemas[name]).items()):
        t, default, null, needs = kind(schema)
        todo += sorted(needs)
        if t == "JsonElement":
            null = False
        if null or (not must and default not in ("emptyList()", "emptyMap()", "JsonNull")):
            t, default = t + "?", "null"
        elif default is None:
            default = f"{t}()"
        label = camel(field)
        note = "" if snake(label) == field else f'@SerialName("{field}") '
        lines.append(f"{note}val {label}: {t} = {default},")
    rows, row = [], "   "
    for one in lines:
        if len(row) + len(one) > 150:
            rows.append(row)
            row = "   "
        row += " " + one
    code[name] = f"@Serializable\ndata class {name}(\n" + "\n".join(rows + [row]) + "\n)\n"

OUT.parent.mkdir(exist_ok=True)
OUT.write_text(
    HEAD + "\npackage at.linuxio.predatarr.data.gen\n\nimport kotlinx.serialization.SerialName\nimport kotlinx.serialization.Serializable\n"
    "import kotlinx.serialization.json.JsonElement\nimport kotlinx.serialization.json.JsonNull\n\n" + "\n".join(code[n] for n in sorted(code))
)
LIST.write_text(
    HEAD + "\npackage at.linuxio.predatarr\n\n" + "".join(f"import at.linuxio.predatarr.data.gen.{n} as {n}_\n" for n in sorted(code)) + "import kotlinx.serialization.descriptors.SerialDescriptor\n\n"
    "val generated: Map<String, SerialDescriptor> = mapOf(\n" + "".join(f'    "{n}" to {n}_.serializer().descriptor,\n' for n in sorted(code)) + ")\n"
)
print(f"{len(code)} types")
