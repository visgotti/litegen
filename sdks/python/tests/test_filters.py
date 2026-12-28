"""Lists narrowed to what one is looking for, and the calls that came with them."""
from __future__ import annotations

import json
from typing import Any

import httpx
import pytest
import respx

from .clients import Both

EMPTY = {"data": [], "total": 0, "page": 1, "per_page": 50, "total_pages": 0}
WHOSE = {"key_id": "k1", "end_user": "alice", "to": "2026-12-31", "org_id": "o1", "media_type": "image", "model": "m", "status": "failed"}
LOG = {**WHOSE, "id": "litegen-img-1", "user_id": "u1", "tag": "a", "provider": "p"}
FROM = {"from_": "2026-12-01"}

CASES = [
    pytest.param(lambda c: c.logs.list(**LOG, **FROM), "/v1/logs", {**LOG, "from": "2026-12-01", "page": "1", "per_page": "50"}, id="logs.list"),
    pytest.param(lambda c: c.logs.iterate(**LOG, **FROM), "/v1/logs", {**LOG, "from": "2026-12-01", "per_page": "100"}, id="logs.iterate"),
    pytest.param(lambda c: c.logs.export_csv(**LOG, **FROM), "/v1/logs", {**LOG, "from": "2026-12-01", "format": "csv"}, id="logs.export_csv"),
    pytest.param(lambda c: c.logs.get("l1", org_id="o1"), "/v1/logs/l1", {"org_id": "o1"}, id="logs.get"),
    pytest.param(lambda c: c.generations.list(**WHOSE, **FROM), "/v1/generations", {**WHOSE, "from": "2026-12-01", "page": "1", "per_page": "50"}, id="generations.list"),
    pytest.param(lambda c: c.generations.iterate(**WHOSE, user_id="u1", tag="a"), "/v1/generations", {**WHOSE, "user_id": "u1", "tag": "a", "per_page": "100"}, id="generations.iterate"),
    pytest.param(lambda c: c.stats.get(days=7, org_id="o1"), "/v1/stats", {"days": "7", "org_id": "o1"}, id="stats.get"),
    pytest.param(lambda c: c.spend.logs(status="failed", id="i1"), "/v1/spend/logs", {"status": "failed", "id": "i1", "page": "1", "per_page": "50"}, id="spend.logs"),
    pytest.param(lambda c: c.spend.report(status="failed", group_by="key"), "/v1/spend/report", {"status": "failed", "group_by": "key"}, id="spend.report"),
    pytest.param(lambda c: c.audit.list(actor="ann@example.com", target_id="k1"), "/v1/audit", {"actor": "ann@example.com", "target_id": "k1", "page": "1", "per_page": "50"}, id="audit.list"),
    pytest.param(lambda c: c.audit.export_csv(actor="k2"), "/v1/audit", {"actor": "k2", "format": "csv"}, id="audit.export_csv"),
    pytest.param(lambda c: c.keys.list(q="shop", status="blocked"), "/v1/keys", {"q": "shop", "status": "blocked"}, id="keys.list"),
    pytest.param(lambda c: c.models.list(supports=["transparent_background", "image_to_image"], task="generate"), "/v1/models", {"supports": "transparent_background,image_to_image", "task": "generate"}, id="models.list"),
    pytest.param(lambda c: c.models.list(supports="image_to_image"), "/v1/models", {"supports": "image_to_image"}, id="models.list by one thing"),
    pytest.param(lambda c: c.admin.models.list(provider="fal", source="runtime", disabled=False), "/v1/admin/models", {"provider": "fal", "source": "runtime", "disabled": "false"}, id="admin.models.list"),
]


@respx.mock
@pytest.mark.parametrize(("call", "path", "query"), CASES)
def test_a_list_is_narrowed_by(both: Both, call: Any, path: str, query: dict[str, str]) -> None:
    route = respx.route().mock(return_value=httpx.Response(200, json=EMPTY))
    both(call)
    assert (route.calls[0].request.url.path, dict(route.calls[0].request.url.params)) == (path, query)


@respx.mock
@pytest.mark.parametrize("call", [
    lambda c: c.logs.list(customer="alice"), lambda c: c.logs.iterate(customer="alice"), lambda c: c.logs.export_csv(customer="alice"),
    lambda c: c.generations.list(customer="alice"), lambda c: c.audit.list(customer="alice"), lambda c: c.spend.report(customer="alice"),
    lambda c: c.spend.logs(customer="alice"),
])
def test_a_filter_there_is_none_of_is_refused_and_not_left_out(both: Both, call: Any) -> None:
    # The server would answer every row, as if nothing had been asked.
    route = respx.route().mock(return_value=httpx.Response(200, json=EMPTY))
    with pytest.raises(TypeError, match="'customer'"):
        both(call)
    assert route.call_count == 0


@respx.mock
def test_a_key_is_made_with_its_scopes_as_a_list_and_its_budget_and_told_who_it_is(both: Both) -> None:
    route = respx.route().mock(return_value=httpx.Response(200, json={"id": "k1"}))
    both(lambda c: c.keys.create("shop", scopes=["generate", "read"], limits={"max_budget_usd": 20, "budget_duration": "1mo"}))
    assert json.loads(route.calls.last.request.content) == {
        "name": "shop", "scopes": ["generate", "read"], "limits": {"max_budget_usd": 20, "budget_duration": "1mo"},
    }
    assert both(lambda c: c.keys.current()) == {"id": "k1"}
    assert route.calls.last.request.url.path == "/v1/auth/key"


@respx.mock
def test_a_kept_file_comes_whole_or_small_for_the_row_of_a_list(both: Both) -> None:
    route = respx.route().mock(return_value=httpx.Response(200, content=b"file"))
    assert both(lambda c: c.generations.download_asset("g1", 0)) == b"file"
    assert both(lambda c: c.generations.download_thumbnail("g1", 0)) == b"file"
    assert [call.request.url.raw_path for call in route.calls] == [b"/v1/generations/g1/assets/0", b"/v1/generations/g1/assets/0?thumbnail=true"]


@respx.mock
def test_the_operator_sends_a_test_alert_and_hears_what_became_of_it(both: Both) -> None:
    said = {"delivered": False, "status_code": 410, "error": "gone"}
    route = respx.route().mock(return_value=httpx.Response(200, json=said))
    assert both(lambda c: c.admin.test_alert()) == said
    assert (route.calls.last.request.method, route.calls.last.request.url.path) == ("POST", "/v1/admin/alerts/test")


@respx.mock
def test_the_operator_asks_about_a_key_and_stops_an_organization(both: Both) -> None:
    route = respx.route().mock(return_value=httpx.Response(200, json={"id": "o1"}))
    asked = []
    for call in (
        lambda c: c.admin.providers.check("openai"), lambda c: c.admin.orgs.suspend("o/1", reason="unpaid"), lambda c: c.admin.orgs.suspend("o1"),
        lambda c: c.admin.orgs.resume("o1"),
    ):
        both(call)
        request = route.calls.last.request
        asked.append((request.method, request.url.raw_path.decode(), request.content))
    assert asked == [
        ("POST", "/v1/admin/providers/openai/check", b""),
        ("POST", "/v1/admin/orgs/o%2F1/suspend", b'{"reason":"unpaid"}'),
        ("POST", "/v1/admin/orgs/o1/suspend", b"{}"),
        ("POST", "/v1/admin/orgs/o1/resume", b""),
    ]


@respx.mock
def test_an_account_changes_its_address_or_its_password_or_both(both: Both) -> None:
    route = respx.route().mock(return_value=httpx.Response(200, json={"id": "u1"}))
    both(lambda c: c.account.patch(current_password="old", email="ann@example.com"))
    assert json.loads(route.calls.last.request.content) == {"current_password": "old", "email": "ann@example.com"}
    both(lambda c: c.account.patch(current_password="old", new_password="new"))
    assert json.loads(route.calls.last.request.content) == {"current_password": "old", "new_password": "new"}
