"""Running one test on both clients: a call written once, for the sync client
as it is and for the async one awaited."""
from __future__ import annotations

import asyncio
import inspect
from collections.abc import Callable
from typing import Any

import pytest

from litegen import AsyncLiteGenClient, LiteGenClient

# Takes a client, and returns what a call on it returned, or a job.
Use = Callable[[Any], Any]


class Both:
    """``both(use, **options)`` makes a client of ``kind`` and gives what ``use`` comes to on it."""

    def __init__(self, kind: str) -> None:
        self.kind = kind

    def __call__(self, use: Use, **options: Any) -> Any:
        if self.kind == "sync":
            with LiteGenClient(**options) as client:
                made = use(client)
                if hasattr(made, "result"):
                    return made.result()
                return list(made) if inspect.isgenerator(made) else made

        async def run() -> Any:
            async with AsyncLiteGenClient(**options) as client:
                made = use(client)
                if inspect.isasyncgen(made):
                    return [row async for row in made]
                return await made if inspect.isawaitable(made) else made

        return asyncio.run(run())


@pytest.fixture(params=["sync", "async"])
def both(request: pytest.FixtureRequest) -> Both:
    return Both(request.param)


@pytest.fixture
def pauses(monkeypatch: pytest.MonkeyPatch) -> list[float]:
    """Lets every pause of a client pass at once, and lists how long each would have been."""
    taken: list[float] = []
    at_once = asyncio.sleep

    async def sleep(seconds: float) -> None:
        taken.append(seconds)
        await at_once(0)

    monkeypatch.setattr("time.sleep", taken.append)
    monkeypatch.setattr("asyncio.sleep", sleep)
    return taken
