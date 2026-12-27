"""Lists that the server answers in pages, gone through to their end."""
from __future__ import annotations

import inspect
from typing import Any

import httpx
import pytest
import respx

from litegen import LiteGenAPIError

from .clients import Both


def listing(total: int, growth: int = 0) -> respx.Route:
    """A list of ``total`` rows in pages, the newest first, with ``growth`` new ones before every page after the first."""
    asked = 0

    def answer(request: httpx.Request) -> httpx.Response:
        nonlocal asked
        there = total + growth * asked
        asked += 1
        page, per_page = int(request.url.params.get("page", 1)), int(request.url.params["per_page"])
        rows = [{"id": f"r{there - i}"} for i in range(there)][(page - 1) * per_page : page * per_page]
        return httpx.Response(200, json={"data": rows, "total": there, "page": page, "per_page": per_page, "total_pages": -(-there // per_page)})

    return respx.route().mock(side_effect=answer)


LISTS = [
    pytest.param("/v1/generations", lambda c, **o: c.generations.iterate(**o), id="generations"),
    pytest.param("/v1/logs", lambda c, **o: c.logs.iterate(**o), id="logs"),
    pytest.param("/v1/audit", lambda c, **o: c.audit.iterate(**o), id="audit"),
    pytest.param("/v1/spend/logs", lambda c, **o: c.spend.iterate_logs(**o), id="spend.logs"),
    pytest.param("/v1/keys/k1/webhook-deliveries", lambda c, **o: c.keys.iterate_webhook_deliveries("k1", **o), id="webhook deliveries"),
]


@respx.mock
@pytest.mark.parametrize(("path", "iterate"), LISTS)
def test_every_row_comes_once_page_after_page(both: Both, path: str, iterate: Any) -> None:
    route = listing(7)
    assert [row["id"] for row in both(lambda c: iterate(c, per_page=3))] == ["r7", "r6", "r5", "r4", "r3", "r2", "r1"]
    assert [call.request.url.params.get("page", "1") for call in route.calls] == ["1", "2", "3"]
    assert {call.request.url.path for call in route.calls} == {path}
    respx.clear()
    listing(7, growth=1)
    assert [row["id"] for row in both(lambda c: iterate(c, per_page=3))] == ["r7", "r6", "r5", "r4", "r3", "r2", "r1"]
    respx.clear()
    listing(0)
    assert both(lambda c: iterate(c)) == []


@respx.mock
def test_no_page_is_asked_for_that_nobody_goes_to(both: Both) -> None:
    route = listing(90)

    def take(client: Any) -> Any:
        rows = client.generations.iterate(per_page=3)
        if both.kind == "sync":
            return [next(rows)["id"] for _ in range(4)]

        async def four() -> list[str]:
            return [(await rows.__anext__())["id"] for _ in range(4)]

        return four()

    assert both(take) == ["r90", "r89", "r88", "r87"]
    assert route.call_count == 2


@respx.mock
def test_filters_go_with_every_page(both: Both) -> None:
    route = listing(4)
    both(lambda c: c.logs.iterate(per_page=2, status="failed", from_="2026-12-01", metadata={"project": "a"}))
    both(lambda c: c.audit.iterate(per_page=2, action="key.create"))
    both(lambda c: c.spend.iterate_logs(per_page=2, end_user="alice"))
    queries = [dict(call.request.url.params) for call in route.calls]
    assert [q for q in queries if q.get("status") == "failed" and q["from"] == "2026-12-01" and q["metadata.project"] == "a"] == queries[:2]
    assert [q["action"] for q in queries[2:4]] == ["key.create"] * 2
    assert [q["end_user"] for q in queries[4:]] == ["alice"] * 2


@respx.mock
def test_a_page_that_is_refused_raises(both: Both) -> None:
    respx.route().mock(side_effect=[
        httpx.Response(200, json={"data": [{"id": "a"}], "total": 2, "page": 1, "per_page": 1, "total_pages": 2}),
        httpx.Response(403, json={"error": {"message": "no", "type": "x", "code": "forbidden"}}),
    ])
    with pytest.raises(LiteGenAPIError, match="no"):
        both(lambda c: c.generations.iterate())


def test_what_a_list_takes_its_iterate_takes_too() -> None:
    from litegen import AsyncLiteGenClient

    c = AsyncLiteGenClient()
    for page_of, iterate in [
        (c.generations.list, c.generations.iterate), (c.logs.list, c.logs.iterate), (c.audit.list, c.audit.iterate),
        (c.spend.logs, c.spend.iterate_logs), (c.keys.list_webhook_deliveries, c.keys.iterate_webhook_deliveries),
    ]:
        assert set(inspect.signature(page_of).parameters) - {"page"} == set(inspect.signature(iterate).parameters)
