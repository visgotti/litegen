#!/usr/bin/env python3
"""The OpenAPI document as the Python generator reads it: python-codegen-spec.py <openapi.json> <out>.

A generation request may come as JSON, or as a form that carries its files
(docs/uploads.md), so its route is described for both. The generator would send
every typed request as the form, and a form without its boundary, which the
server can't read. So it gets the JSON alone; the client sends files with
`uploads.send`. A route that takes nothing but a form, as OpenAI's SDKs send one
to edit an image, it doesn't get at all: its function could only ever fail.
"""
import json
import sys
from pathlib import Path

FORM = "multipart/form-data"

source, out = map(Path, sys.argv[1:3])
spec = json.loads(source.read_text())
for path in spec["paths"].values():
    for method, operation in list(path.items()):
        content = operation.get("requestBody", {}).get("content", {}) if isinstance(operation, dict) else {}
        if "application/json" in content:
            content.pop(FORM, None)
        elif FORM in content:
            del path[method]
spec["paths"] = {route: path for route, path in spec["paths"].items() if path}
out.write_text(json.dumps(spec))
