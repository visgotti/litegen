"""The static types are what the API's document says, and what the clients'
methods answer.

``litegen/_schemas.py`` is generated from ``sdks/openapi.json``. The generator
is held here to what it is for, by reading the document a second way: the same
keys, the same required keys, the same nullability and the same enum values. And
each method answers the type that the document gives its route, and takes what
the document lets it be narrowed by.
"""
from __future__ import annotations

import inspect
import json
import re
import runpy
from pathlib import Path
from types import SimpleNamespace
from typing import Any, Iterator, get_args

import pytest
from typing_extensions import get_type_hints, is_typeddict

import litegen._schemas
import litegen.async_client
from litegen import types as t

SDKS = Path(__file__).resolve().parents[2]
SCRIPT = SimpleNamespace(**runpy.run_path(str(SDKS / "scripts" / "python-types.py")))
DOCUMENT: dict[str, Any] = json.loads((SDKS / "openapi.json").read_text(encoding="utf-8"))
SCHEMAS: dict[str, Any] = DOCUMENT["components"]["schemas"]


def test_the_types_are_what_the_script_writes() -> None:
    assert SCRIPT.OUTPUT.read_text(encoding="utf-8") == SCRIPT.python_types(SCRIPT.SOURCE.read_text(encoding="utf-8")), (
        "the document changed, or _schemas.py was edited by hand: run python3 sdks/scripts/python-types.py"
    )
    for name in litegen._schemas.__all__:
        assert getattr(t, name) is getattr(litegen._schemas, name)


def _resolve(name: str) -> tuple[dict[str, Any], set[str]]:
    """A schema's properties and required keys, with ``allOf`` composition flattened."""
    schema = SCHEMAS[name]
    props: dict[str, Any] = {}
    required: set[str] = set()
    for part in schema.get("allOf", [schema]):
        if "$ref" in part:
            p, r = _resolve(part["$ref"].rsplit("/", 1)[-1])
        else:
            p, r = part.get("properties", {}), set(part.get("required", []))
        props.update(p)
        required |= r
    return props, required


def _keys(td: Any) -> set[str]:
    return set(td.__required_keys__ | td.__optional_keys__)


def _nullable(prop: dict[str, Any]) -> bool | None:
    """Whether the document lets this property be ``null``; ``None`` when the
    property is untyped (any JSON value, null included)."""
    if "type" in prop:
        types = prop["type"]
        return "null" in types if isinstance(types, list) else types == "null"
    variants = prop.get("oneOf") or prop.get("anyOf")
    if variants:
        return any(v.get("type") == "null" for v in variants)
    if "$ref" in prop:
        return False
    return None


OBJECTS = sorted(n for n, schema in SCHEMAS.items() if not {"enum", "oneOf"} & set(schema) and n not in SCRIPT.PARAMS)
ENUMS = sorted(n for n, schema in SCHEMAS.items() if "enum" in schema)


def test_every_schema_has_a_type() -> None:
    for name in SCHEMAS:
        assert hasattr(t, SCRIPT.NAMES.get(name) or SCRIPT.PARAMS.get(name) or name)
    assert len(OBJECTS) > 180 and len(ENUMS) > 45


@pytest.mark.parametrize("schema_name", OBJECTS)
def test_an_object_has_the_keys_the_document_gives_it(schema_name: str) -> None:
    td = getattr(t, SCRIPT.NAMES.get(schema_name, schema_name))
    props, required = _resolve(schema_name)
    assert is_typeddict(td)
    assert _keys(td) == set(props)
    assert set(td.__required_keys__) == required
    hints = get_type_hints(td)
    for key, prop in props.items():
        nullable = _nullable(prop)
        if nullable is None:
            assert hints[key] is Any, f"{td.__name__}.{key} is untyped JSON in the document"
        else:
            assert (type(None) in get_args(hints[key])) == nullable, f"{td.__name__}.{key}: the document says nullable={nullable}"


@pytest.mark.parametrize("schema_name", ENUMS)
def test_an_enum_has_the_values_the_document_gives_it(schema_name: str) -> None:
    assert set(get_args(getattr(t, schema_name))) == set(SCHEMAS[schema_name]["enum"])


@pytest.mark.parametrize(("schema_name", "params"), SCRIPT.PARAMS.items())
def test_a_request_takes_every_field_but_n_and_needs_the_model_alone(schema_name: str, params: str) -> None:
    # `n` above 1 is refused (`param_out_of_range`), and 0 or 1 is what leaving
    # it out already means. Which others are needed is each model's to say.
    td = getattr(t, params)
    assert _keys(td) == set(_resolve(schema_name)[0]) - {"n"}
    assert set(td.__required_keys__) == {"model"}


# ─── What the methods answer ─────────────────────────────────────────────────


def _route(path: str) -> str:
    return re.sub(r"\{[^}]+\}", "{}", path.split("?")[0])


def _answers() -> dict[str, Any]:
    """The schema each operation answers with, if it answers JSON."""
    found: dict[str, Any] = {}
    for path, item in DOCUMENT["paths"].items():
        for method, operation in item.items():
            for status, answer in operation.get("responses", {}).items():
                if status.startswith("2") and method.upper() in ("GET", "POST", "PUT", "PATCH", "DELETE"):
                    schema = answer.get("content", {}).get("application/json", {}).get("schema")
                    found.setdefault(f"{method.upper()} {_route(path)}", schema)
    return found


def _named(schema: Any) -> str:
    if schema is None:
        return "None"
    if schema.get("type") == "array":
        return f"list[{_named(schema['items'])}]"
    name = schema.get("$ref", "Any").rsplit("/", 1)[-1]
    return SCRIPT.NAMES.get(name, name)


def _rows_of(schema: Any) -> str:
    """What the rows of a list are, in an envelope or without one."""
    if "$ref" in schema:
        name = schema["$ref"].rsplit("/", 1)[-1]
        if name.startswith("PaginatedResponse_"):
            return name.removeprefix("PaginatedResponse_")
        return _rows_of(SCHEMAS[name]["properties"]["data"])
    return _named(schema["items"])


# Answers that are more, or other, than one JSON document.
OF_ITS_OWN = {
    "images.generate", "images.submit",  # one route, which answers either
    "images.get_status", "images.wait_for_completion", "images.poll",  # `ImageGenerationState`
    "models3d.convert", "logs.export_csv", "audit.export_csv",  # files
    "generations.download_asset", "generations.download_thumbnail", "generations.download_signed",
    "videos.generate", "models3d.generate",  # jobs
    "uploads.send",  # two requests
}


def test_every_method_answers_what_the_document_gives_its_route() -> None:
    answers = _answers()
    not_yet = json.loads((SDKS / "contract-allowlist.json").read_text(encoding="utf-8"))["known_undocumented"]["paths"]
    checked = 0
    for called, method, operation in _calls():
        if called in OF_ITS_OWN or operation in not_yet:
            continue
        schema = answers[operation]
        said = str(inspect.signature(method).return_annotation)
        expected = {
            "list": lambda: f"list[{_rows_of(schema)}]",
            "AsyncIterator": lambda: f"AsyncIterator[{_rows_of(schema)}]",
        }.get(said.partition("[")[0], lambda: _named(schema))()
        assert said == expected, called
        checked += 1
    assert checked > 100


# Which page of a list, in which form, how a report is grouped, and how large a picture is (`download_thumbnail`).
NO_FILTER = {"page", "per_page", "format", "group_by", "thumbnail"}


def test_every_list_is_narrowed_by_all_that_the_document_has_for_it() -> None:
    documented = {
        f"GET {_route(path)}": {p["name"] for p in item["get"].get("parameters", []) if p["in"] == "query"} - NO_FILTER
        for path, item in DOCUMENT["paths"].items() if "get" in item
    }
    missing = {called: sorted(documented.get(operation, set()) - _arguments(method)) for called, method, operation in _calls()}
    del missing["generations.download_signed"]  # it is given the link, whose query is whole
    assert {called: names for called, names in missing.items() if names} == {}
    assert _arguments(litegen.async_client._AsyncLogs.list) >= {"page", "metadata", "model", "from"}


def _arguments(method: Any) -> set[str]:
    """What a method takes, its filters each by its own name."""
    names: set[str] = set()
    for name, parameter in inspect.signature(method).parameters.items():
        filters = re.fullmatch(r"Unpack\[(\w+)\]", str(parameter.annotation))
        names |= _keys(getattr(t, filters[1])) if filters else {name}
    return {name.rstrip("_") for name in names}


def _calls() -> Iterator[tuple[str, Any, str]]:
    """Every method that asks one route: what it is called, and its route."""
    for namespace, kind in _namespaces(litegen.AsyncLiteGenClient()):
        for name, method in inspect.getmembers(kind, inspect.isfunction):
            source = inspect.getsource(method)
            route = re.search(r'"(GET|POST|PUT|PATCH|DELETE)"\s*,\s*f?"(/[^"]+)"', source)
            pages = re.search(r'_(?:every_page|each_row)\(f?"(/[^"]+)"', source)
            if not name.startswith("_") and (route or pages):
                yield f"{namespace}.{name}", method, f"{route[1]} {_route(route[2])}" if route else f"GET {_route(pages[1])}"  # type: ignore[index]


def _namespaces(client: Any, path: str = "") -> Any:
    for name, member in vars(client).items():
        if not name.startswith("_"):
            yield f"{path}{name}", type(member)
            yield from _namespaces(member, f"{path}{name}.")
