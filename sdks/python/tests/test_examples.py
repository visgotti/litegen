"""Every request the SDKs' READMEs, their examples and the website show is one
the server takes, for a model that isn't about to go (the npm page's quick start
named two models the catalog doesn't have, both ``generate-image`` examples a
quality it refuses, and later a model its vendor was shutting down).

Each is posted to its family's ``/cost`` route, which checks a request as the
generation does and calls no vendor. ``litegen-core/tests/api/request_fields_api.rs``
does the same for the README's curl examples.
"""
from __future__ import annotations

import ast
import json
import re
from pathlib import Path
from typing import Any, Iterator

import httpx
import pytest

from .conftest import MASTER_KEY, new_owner

REPO = Path(__file__).resolve().parents[3]
PAGES = [
    *sorted((REPO / "sdks").glob("*/README.md")),
    *sorted((REPO / "sdks").glob("*/examples/*")),
    REPO / "docs" / "async-images.md",
    REPO / "apps" / "landing" / "src" / "config" / "samples.ts",
]
CALL = re.compile(r"\.(images|videos|models3d)\.(?:generate|submit)\(")
# What the clients keep to themselves.
NOT_SENT = {
    "interval", "timeout", "wait_seconds", "end_user", "tags", "idempotency_key", "keep_outputs", "request_timeout", "max_retries",
    "extra_headers",
}
PIXEL = (
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
)


def _until_closed(text: str, start: int) -> str:
    """``text`` from ``start`` to the bracket that closes the one before it."""
    depth, quote = 1, ""
    for i in range(start, len(text)):
        c = text[i]
        if quote:
            quote = "" if c == quote and text[i - 1] != "\\" else quote
        elif c in "\"'`":
            quote = c
        elif c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth == 0:
                return text[start:i]
    raise AssertionError(f"a call that never closes: {text[start:start + 80]}")


def _value(node: ast.expr) -> Any:
    """What an argument is, with something made up for what the program works out (``photo["id"]``)."""
    if isinstance(node, ast.List):
        return [_value(item) for item in node.elts]
    if isinstance(node, ast.Dict):
        return {ast.literal_eval(key): _value(value) for key, value in zip(node.keys, node.values) if key}
    return node.value if isinstance(node, ast.Constant) else "made-up"


def _python_request(arguments: str) -> dict[str, Any]:
    call = ast.parse(f"f({arguments})", mode="eval").body
    assert isinstance(call, ast.Call)
    return {k.arg: _value(k.value) for k in call.keywords if k.arg and k.arg not in NOT_SENT}


def _typescript_request(arguments: str) -> dict[str, Any]:
    text = arguments.strip().replace("...photo.reference", "type: 'upload', value: 'made-up'")
    literal = re.sub(r"(?m)(?<!:)//.*$", "", text[1:])
    literal = "{" + _until_closed(literal, 0) + "}"
    literal = re.sub(r"'([^']*)'", lambda m: json.dumps(m[1]), literal)
    literal = re.sub(r"([{,]\s*)(\w+)\s*:", r'\1"\2":', literal)
    return json.loads(re.sub(r",(\s*[}\]])", r"\1", literal))


def _requests() -> Iterator[tuple[str, str, dict[str, Any]]]:
    for page in PAGES:
        text = page.read_text(encoding="utf-8")
        named = dict(re.findall(r"const (\w+) = '([^']*)'", text))
        text = re.sub(r"\$\{(\w+)\}", lambda m: named.get(m[1], m[0]), text)
        for call in CALL.finditer(text):
            arguments = _until_closed(text, call.end())
            if "..." in arguments or "…" in arguments or not arguments.strip():
                continue  # an outline of a call
            read = _typescript_request if arguments.lstrip().startswith("{") else _python_request
            line = text.count("\n", 0, call.start()) + 1
            yield f"{page.relative_to(REPO)}:{line}", call[1], read(arguments)


REQUESTS = list(_requests())


def test_the_pages_were_read() -> None:
    read = {where.split(":")[0] for where, _, _ in REQUESTS}
    assert read >= {
        "sdks/python/README.md", "sdks/typescript/README.md", "apps/landing/src/config/samples.ts",
        "sdks/python/examples/generate_image.py", "sdks/typescript/examples/generate-image.ts",
    }
    assert len(REQUESTS) >= 15


@pytest.fixture(scope="module")
def quotes(base_url: str) -> Iterator[httpx.Client]:
    """A client for the server, with every vendor the pages name set up."""
    vendors = sorted({request["model"].split("/")[0] for _, _, request in REQUESTS} - {"mock"})
    with httpx.Client(base_url=base_url, headers={"authorization": f"Bearer {MASTER_KEY}"}, timeout=30) as admin:
        for vendor in vendors:
            r = admin.put(f"/v1/admin/providers/{vendor}", json={"api_key": "not-a-real-key"})
            assert r.status_code == 200, f"{vendor}: {r.text}"
        with new_owner(base_url) as owner:
            with httpx.Client(base_url=base_url, headers={"authorization": f"Bearer {owner.api_key}"}, timeout=30) as http:
                yield http
        for vendor in vendors:
            admin.delete(f"/v1/admin/providers/{vendor}")


@pytest.mark.parametrize("family,request_body", [r[1:] for r in REQUESTS], ids=[r[0] for r in REQUESTS])
def test_the_server_takes_the_request(quotes: httpx.Client, family: str, request_body: dict[str, Any]) -> None:
    body = dict(request_body)
    if "reference_images" in body:  # their URLs are made up
        body["reference_images"] = [{**ref, "type": "base64", "value": PIXEL} for ref in body["reference_images"]]
    r = quotes.post(f"/v1/{family}/cost", json=body)
    assert r.status_code == 200, f"{body}: {r.text}"
    if body.get("strict", True):
        assert "x-litegen-dropped-params" not in r.headers
    model = quotes.get(f"/v1/models/{body['model']}").json()
    assert model["status"] == "active", f"{body['model']} goes on {model.get('retires_at')}: show {model.get('replaced_by')}"


def _name(folder: Path) -> str:
    """What the package in ``folder`` is called."""
    if (folder / "package.json").exists():
        return json.loads((folder / "package.json").read_text(encoding="utf-8"))["name"]
    return re.search(r'(?m)^name = "([^"]+)"', (folder / "pyproject.toml").read_text(encoding="utf-8"))[1]  # type: ignore[index]


def _packed(folder: Path) -> str:
    """What ``npm pack`` calls the file it makes of the package in ``folder``."""
    package = json.loads((folder / "package.json").read_text(encoding="utf-8"))
    return f"{package['name'].removeprefix('@').replace('/', '-')}-{package['version']}.tgz"


def test_every_install_command_names_a_package_of_this_repository() -> None:
    # The website said `pip install litegen`, a name this project
    # doesn't publish, so whoever holds it on PyPI was one paste away from the
    # visitor's machine and API key.
    sdks = REPO / "sdks"
    converter = REPO / "packages" / "3d-converter"
    ours = {
        "pip": {_name(sdks / "python"), _name(converter / "python")},
        "npm": {_name(sdks / "typescript"), _name(converter / "js")},
    }
    pages = [
        REPO / "README.md", sdks / "README.md", *sdks.glob("*/README.md"), REPO / "apps" / "landing" / "src" / "config" / "samples.ts",
        *(REPO / "docs").glob("*.md"), *(REPO / "docs" / "mcp").rglob("*.md"),
        *(p for p in (REPO / "packages").rglob("README.md") if "node_modules" not in p.parts),
    ]
    named = []
    for page in pages:
        text, where = page.read_text(encoding="utf-8"), str(page.relative_to(REPO))
        # By the name it will have on a registry.
        named += [(where, "pip", name) for name in re.findall(r"pip install (litegen[\w-]*)(?![\w/-])", text)]
        named += [(where, "npm", name) for name in re.findall(r"npm (?:install|i) (@litegen/[\w-]+)", text)]
        # From this repository: the name, and the folder it is in.
        for name, folder in re.findall(r"pip install [\"'](\S+) @ git\+https://github\.com/visgotti/litegen(?:\.git)?#subdirectory=([\w/-]+)[\"']", text):
            assert _name(REPO / folder) == name, where
            named.append((where, "pip", name))
        # From a copy of it: the folder, once something was built there or above.
        built = [cd or script for cd, script in re.findall(r"cd litegen/([\w/-]*\w)|^litegen/([\w/-]*\w)/scripts/", text, re.MULTILINE)]
        for kind, path in re.findall(r"(npm|pip) (?:install|i) (?:\./)?litegen/([\w/.*-]*\w)", text):
            folder, _, file = path.rpartition("/") if path.endswith(".tgz") else path.partition("/dist/")
            assert any(f"{folder}/".startswith(f"{at}/") for at in built), f"{where}: it has to be built before it can be installed"
            named.append((where, kind, _name(REPO / folder)))
            if kind == "npm":
                # Of a folder npm installs what it is built with too: a hundred packages, for the SDK.
                assert (file, "npm pack)" in text) == (_packed(REPO / folder), True), f"{where}: install the file that `npm pack` makes"
    assert len(named) >= 6, named
    assert [n for n in named if n[2] not in ours[n[1]]] == []
