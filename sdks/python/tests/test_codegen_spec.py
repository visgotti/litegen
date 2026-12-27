"""What the generator of ``litegen._generated`` is given to read."""
from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path
from typing import Any

SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "python-codegen-spec.py"


def test_a_form_is_left_out_and_a_route_that_takes_nothing_else_with_it(tmp_path: Path) -> None:
    # The generated client can't send one: see the script.
    def taking(*kinds: str) -> dict[str, Any]:
        return {"requestBody": {"content": {kind: {"schema": {}} for kind in kinds}}}

    read: dict[str, Any] = {"responses": {}}
    (tmp_path / "in.json").write_text(json.dumps({"paths": {
        "/generations": {"post": taking("application/json", "multipart/form-data"), "get": read},
        "/edits": {"post": taking("multipart/form-data")},
        "/both": {"post": taking("multipart/form-data"), "get": read},
        "/files": {"put": taking("application/octet-stream")},
    }}), encoding="utf-8")
    subprocess.run([sys.executable, str(SCRIPT), str(tmp_path / "in.json"), str(tmp_path / "out.json")], check=True)
    assert json.loads((tmp_path / "out.json").read_text(encoding="utf-8"))["paths"] == {
        "/generations": {"post": taking("application/json"), "get": read},
        "/both": {"get": read},
        "/files": {"put": taking("application/octet-stream")},
    }
