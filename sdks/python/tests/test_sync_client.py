"""``client.py`` is ``async_client.py`` without its ``async`` and ``await``."""
from __future__ import annotations

import inspect
import runpy
from pathlib import Path
from types import SimpleNamespace

import litegen.async_client
import litegen.client

SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "python-sync-client.py"


def _script() -> SimpleNamespace:
    """The script's names. Importing it would leave a ``__pycache__`` beside it, which git doesn't ignore there."""
    return SimpleNamespace(**runpy.run_path(str(SCRIPT)))


def test_the_sync_client_is_what_the_script_writes() -> None:
    script = _script()
    assert script.OUTPUT.read_text(encoding="utf-8") == script.sync_client(script.SOURCE.read_text(encoding="utf-8")), (
        "async_client.py changed, or client.py was edited by hand: run python3 sdks/scripts/python-sync-client.py"
    )


def test_both_clients_have_the_same_methods_with_the_same_parameters() -> None:
    def methods(client: object, path: str = "") -> dict[str, str]:
        found: dict[str, str] = {}
        for name, member in vars(client).items():
            if name.startswith("_"):
                continue
            for method, function in inspect.getmembers(type(member), inspect.isfunction):
                if not method.startswith("_"):
                    found[f"{path}{name}.{method}"] = str(inspect.signature(function, eval_str=False)).split(" -> ")[0]
            found.update(methods(member, f"{path}{name}."))
        return found

    sync = methods(litegen.LiteGenClient(base_url="http://localhost:4000"))
    asynchronous = methods(litegen.AsyncLiteGenClient(base_url="http://localhost:4000"))
    assert sync == asynchronous
    assert len(sync) > 80
