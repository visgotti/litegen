#!/usr/bin/env python3
"""Write the Python SDK's sync client from its async one.

    python3 sdks/scripts/python-sync-client.py

``sdks/python/litegen/async_client.py`` is written by hand; ``client.py`` beside
it is this script's output, so every route, parameter and docstring is written
once. ``sdks/python/tests/test_sync_client.py`` fails while the two disagree.

The sync client is the same text without ``async`` and ``await``, in code and in
the docstrings' examples alike, under the names below. What isn't that alike (a
job's handle, the hooks httpx calls, reading a file) is written twice by hand in
``_core.py``, ``_jobs.py`` and ``polling.py``, under two names this script swaps.
"""
from __future__ import annotations

import re
from pathlib import Path

PACKAGE = Path(__file__).resolve().parents[1] / "python" / "litegen"
SOURCE = PACKAGE / "async_client.py"
OUTPUT = PACKAGE / "client.py"

DOCSTRING = '''"""Synchronous LiteGen SDK client.

Generated from ``async_client.py`` by ``sdks/scripts/python-sync-client.py``:
edit that file, then run the script."""
'''

# In order: each one sees what those before it left.
REWRITES = [
    (r"\basync (def|for|with)\b", r"\1"),
    (r"\bawait ", ""),
    # Names.
    (r"\bhttpx\.AsyncClient\b", "httpx.Client"),
    (r"\baclose\b", "close"),
    (r"\b__a(enter|exit)__\b", r"__\1__"),
    (r"\bAsyncIterator\b", "Iterator"),
    (r"\bAwaitable\[(\w+)\]", r"\1"),
    (r"\bAwaitable, ", ""),
    (r"\bAsynchronous client\b", "Synchronous client"),
    (r"\bAsync(LiteGenClient|VideoJob|Model3dJob)\b", r"\1"),
    (r"\b_Async(\w+)\b", r"_\1Namespace"),
    (r"\b_async_(hooks|read_file|sleep)\b", r"_\1"),
    (r"\basync_(wait_for_\w+)\b", r"\1"),
    (r"\bapoll_(\w+)\b", r"poll_\1"),
]


def sync_client(source: str) -> str:
    """The sync client's source, from the async one's."""
    module_docstring = re.match(r'""".*?"""\n', source, re.DOTALL)
    if module_docstring is None:
        raise SystemExit(f"{SOURCE} no longer starts with its docstring")
    text = source[module_docstring.end():]
    for pattern, replacement in REWRITES:
        text = re.sub(pattern, replacement, text)
    left = [line for line in text.splitlines() if re.search(r"\b(?:await|asyncio|_?Async[A-Z]\w*|_?async_\w+)\b", line)]
    if left:
        raise SystemExit("still asynchronous after the rewrites:\n" + "\n".join(left))
    return DOCSTRING + text


if __name__ == "__main__":
    OUTPUT.write_text(sync_client(SOURCE.read_text(encoding="utf-8")), encoding="utf-8")
    print(f"wrote {OUTPUT}")
