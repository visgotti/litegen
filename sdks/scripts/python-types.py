#!/usr/bin/env python3
"""Write the Python SDK's static types from the API's document.

    python3 sdks/scripts/python-types.py

``sdks/python/litegen/_schemas.py`` is this script's output: every schema of
``sdks/openapi.json`` as a ``TypedDict`` or a ``Literal``, in the document's own
words, as ``openapi-typescript`` gives them to the TypeScript SDK. The client
answers with plain dicts, which is what a ``TypedDict`` describes. What the SDK
adds of its own is in ``litegen/types.py``, which has these names too.
``sdks/python/tests/test_types_contract.py`` fails while the output is out of
date.
"""
from __future__ import annotations

import json
import keyword
import re
import textwrap
from pathlib import Path
from typing import Any, Iterator

SDKS = Path(__file__).resolve().parents[1]
SOURCE = SDKS / "openapi.json"
OUTPUT = SDKS / "python" / "litegen" / "_schemas.py"

DOCSTRING = '''"""Everything the API's document describes, as static types.

Generated from ``sdks/openapi.json`` by ``sdks/scripts/python-types.py``: run
the script, don't edit this file. Import the names from ``litegen.types``."""
'''

# Where the SDK calls a schema otherwise than the document does.
NAMES = {
    "PaginatedResponse_Generation": "GenerationPage",
    "PaginatedResponse_AuditLogEntry": "AuditLogPage",
    "PaginatedResponse_RequestLog": "RequestLogPage",
    "PaginatedResponse_WebhookDelivery": "WebhookDeliveryPage",
    "SpendLogsResponse": "SpendLogPage",
}

# Requests the client takes as keyword arguments. It leaves out what is None, so
# all but the model may be left out, whatever the document says. `n` it doesn't
# offer: a request makes one image, video or mesh, and the server refuses more.
PARAMS = {
    "ImageGenerationRequest": "ImageGenerateParams",
    "ImageSegmentationRequest": "ImageSegmentParams",
    "VideoGenerationRequest": "VideoGenerateParams",
    "Model3dGenerationRequest": "Model3dGenerateParams",
}
NOT_OFFERED = {"n"}

# What the document leaves open and these requests don't.
KNOWN = {"extra": {"type": "object"}}

# So that a type checker knows by `"data" in answer` that it isn't this one.
FINAL = {"ImageGenerationAccepted"}

# How the members of a union are called that the document gives no name: by what
# their tag says.
MEMBERS = {"SegmentationPrompt": "Segmentation"}

SCALARS = {"string": "str", "integer": "int", "number": "float", "boolean": "bool"}


def words(text: str | None) -> str:
    """A description as a docstring says it: code in double backticks, Python's names for JSON's values."""
    text = re.sub(r"\[(`[^`\]]+`)\](?:\([^)]*\))?", r"\1", (text or "").strip())  # a link of rustdoc's
    for json_value, value in (("null", "None"), ("true", "True"), ("false", "False")):
        text = re.sub(rf"(?<!`)`{json_value}`(?!`)", f"`{value}`", text)
    text = re.sub(r"(?<!`)`(?!`)([^`]+)(?<!`)`(?!`)", r"``\1``", text)
    return text.replace("\\", "\\\\").replace('"""', "'''")


def docstring(text: str | None, indent: str) -> str:
    """``text`` as a docstring, or nothing."""
    blocks: list[str] = []
    for paragraph in re.split(r"\n\s*\n", words(text)):
        # An item of a list begins a line of its own.
        for item in re.split(r"\n(?=\s*(?:[-*]|\d+\.) )", paragraph):
            hang = "  " if re.match(r"\s*(?:[-*]|\d+\.) ", item) else ""
            blocks.append(textwrap.fill(
                " ".join(item.split()), 80, initial_indent=indent + ("" if blocks else '"""'), subsequent_indent=indent + hang,
                break_long_words=False, break_on_hyphens=False,
            ))
        blocks[-1] += "\n"
    body = "\n".join(blocks).rstrip()
    if body.strip() in ("", '"""'):
        return ""
    return body + ('\\"""\n' if body.endswith('"') and not body.endswith('\\"') else '"""\n')


class Writer:
    def __init__(self, schemas: dict[str, Any]) -> None:
        self.schemas = schemas
        self.done: dict[str, str] = {}  # name -> its text, each after what it needs
        for name, page in schemas.items():
            # It spells out the row that its name names.
            if name.startswith("PaginatedResponse_"):
                page["properties"]["data"]["items"] = {"$ref": name.removeprefix("PaginatedResponse_")}

    # ── The document's types, as Python's ──

    def name(self, ref: str) -> str:
        schema = ref.rsplit("/", 1)[-1]
        name = NAMES.get(schema) or PARAMS.get(schema) or schema
        if name not in self.done:
            self.write(schema, name)
        # One that is being written now, since it holds itself, can only be named.
        return name if self.done.get(name) else f'"{name}"'

    def annotation(self, spec: dict[str, Any]) -> str:
        if "$ref" in spec:
            return self.name(spec["$ref"])
        if "enum" in spec:
            values = f"Literal[{', '.join(json.dumps(value) for value in spec['enum'] if value is not None)}]"
            return f"{values} | None" if "null" in spec.get("type", ()) else values
        if "oneOf" in spec:
            return " | ".join(dict.fromkeys(self.annotation(one) for one in sorted(spec["oneOf"], key=lambda one: one.get("type") == "null")))
        kinds = spec.get("type")
        if isinstance(kinds, list):
            return " | ".join(self.annotation({**spec, "type": kind}) for kind in sorted(kinds, key="null".__eq__))
        if kinds == "null":
            return "None"
        if kinds == "array":
            return f"list[{self.annotation(spec.get('items', {}))}]"
        if kinds == "object":
            return f"dict[str, {self.annotation(spec.get('additionalProperties') or {})}]"
        return SCALARS[kinds] if kinds else "Any"

    # ── A schema ──

    def write(self, schema: str, name: str) -> None:
        spec = self.schemas[schema]
        self.done[name] = ""
        if "enum" in spec:
            text = f"{name} = {self.annotation(spec)}\n" + docstring(spec.get("description"), "")
        elif "oneOf" in spec:
            members = [self.member(schema, one) for one in spec["oneOf"]]
            text = f"{name} = {' | '.join(members)}\n" + docstring(spec.get("description"), "")
        else:
            text = self.typed_dict(name, spec, params=schema in PARAMS)
        del self.done[name]
        self.done[name] = text

    def member(self, union: str, spec: dict[str, Any]) -> str:
        """One member of a union, told from the others by its tag."""
        named = next((part["$ref"] for part in spec.get("allOf", []) if "$ref" in part), None)
        if named and "oneOf" in self.schemas[named.rsplit("/", 1)[-1]]:
            return self.name(named)  # a union itself, which no class can add the tag to
        if named:
            name = f"{self.name(named)}Tagged"
        else:
            tag = next(field["enum"][0] for field in spec["properties"].values() if "enum" in field)
            name = MEMBERS.get(union, union) + "".join(word.capitalize() for word in tag.split("_"))
        self.done[name] = self.typed_dict(name, spec)
        return name

    def parts(self, spec: dict[str, Any]) -> Iterator[dict[str, Any]]:
        for part in spec.get("allOf", [spec]):
            yield from self.parts(self.schemas[part["$ref"].rsplit("/", 1)[-1]]) if "$ref" in part else [part]

    def typed_dict(self, name: str, spec: dict[str, Any], params: bool = False) -> str:
        bases = [] if params else [self.name(part["$ref"]) for part in spec.get("allOf", []) if "$ref" in part]
        own = [part for part in spec.get("allOf", [spec]) if "$ref" not in part] if bases else list(self.parts(spec))
        # The needed ones first, in the order the document names them: that is the
        # server's own, `id` before `created`. The rest it has sorted.
        required = [field for part in own for field in part.get("required", [])]
        given = {field: value for part in own for field, value in part.get("properties", {}).items()}
        fields = {field: given[field] for field in ["model" if params else "", *required, *given] if field in given}
        about = spec.get("description")
        lines: list[str] = []
        by_name = all(field.isidentifier() and not keyword.iskeyword(field) for field in fields)
        for field, value in fields.items():
            if params and field in NOT_OFFERED:
                continue
            said = value.get("description") or next((one["description"] for one in value.get("oneOf", []) if "description" in one), None)
            kind = self.annotation(KNOWN.get(field, value) if params else value)
            if params:
                kind = f"Required[{kind}]" if field == "model" else kind
            elif field not in required:
                kind = f"NotRequired[{kind}]"
            if by_name:
                lines.append(f"    {field}: {kind}\n{docstring(said, '    ')}")
            else:
                comment = textwrap.fill(" ".join(words(said).split()), 80, initial_indent="    # ", subsequent_indent="    # ")
                lines.append((f"{comment}\n" if said else "") + f'    "{field}": {kind},\n')
        body = "".join(lines)
        if not by_name:  # a field called `from`, say, is no name in a class
            return f'{name} = TypedDict("{name}", {{\n{body}}})\n' + docstring(about, "")
        described = docstring(about, "    ")
        return (
            ("@final\n" if name in FINAL else "")
            + f"class {name}({', '.join(bases) or 'TypedDict'}{', total=False' if params else ''}):\n"
            + described + ("\n" if described and body else "") + (body or ("" if described else "    pass\n"))
        )

    def everything(self) -> str:
        for schema in sorted(self.schemas):
            self.name(schema)
        text = "\n\n".join(self.done.values())
        names = "".join(f'    "{name}",\n' for name in sorted(self.done))
        used = sorted(word for word in ("Literal", "NotRequired", "Required", "TypedDict", "final") if re.search(rf"\b{word}\b", text))
        return (
            f"{DOCSTRING}from typing import Any\n\nfrom typing_extensions import {', '.join(used)}\n\n__all__ = [\n{names}]\n\n\n{text}"
        )


def python_types(document: str) -> str:
    """The types' source, from the document's."""
    return Writer(json.loads(document)["components"]["schemas"]).everything()


if __name__ == "__main__":
    OUTPUT.write_text(python_types(SOURCE.read_text(encoding="utf-8")), encoding="utf-8")
    print(f"wrote {OUTPUT}")
