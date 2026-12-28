"""What somebody meets in the first minutes: the address, a server that isn't
there, and names a type checker knows."""
from __future__ import annotations

import re
import socket
import threading
from collections.abc import Callable
from typing import Any

import httpx
import pytest
import respx

from litegen import LiteGenAPIError, LiteGenConnectionError, LiteGenError, LiteGenTimeoutError

from .clients import Both


@respx.mock
@pytest.mark.parametrize("base_url", ["http://gw", "http://gw/", "http://gw/v1", "http://gw/v1/"])
def test_the_address_may_be_the_one_openais_sdk_is_given(both: Both, base_url: str, monkeypatch: pytest.MonkeyPatch) -> None:
    route = respx.route().mock(return_value=httpx.Response(200, json={}))
    both(lambda c: c.health.live(), base_url=base_url)
    both(lambda c: c.health.live(), base_url=base_url.replace("gw", "gw/api"))
    monkeypatch.setenv("LITEGEN_BASE_URL", base_url)
    both(lambda c: c.health.live())
    assert [str(call.request.url) for call in route.calls] == ["http://gw/health/live", "http://gw/api/health/live", "http://gw/health/live"]


def test_a_server_that_is_not_there_is_an_error_of_litegens_that_names_the_address(both: Both) -> None:
    # A real connection: nobody listens on port 1.
    with pytest.raises(LiteGenConnectionError, match=r"http://127\.0\.0\.1:1 \(`base_url`\): ConnectionRefusedError: \[Errno \d+\]") as exc:
        both(lambda c: c.models.list(), base_url="http://127.0.0.1:1", max_retries=0)
    assert isinstance(exc.value, LiteGenError)
    # What callers have caught so far, but for the exact class, which is the cause.
    assert isinstance(exc.value, httpx.TransportError)
    assert isinstance(exc.value.__cause__, httpx.ConnectError)


@respx.mock
@pytest.mark.parametrize(("thrown", "words"), [
    (httpx.RemoteProtocolError("peer closed connection without sending complete message body"), "cut: peer closed"),
    (httpx.ReadError(""), "cut: ReadError"),
    (httpx.UnsupportedProtocol("Request URL is missing an 'http://' or 'https://' protocol."), "`base_url`"),
])
def test_a_connection_that_failed_says_how(both: Both, thrown: Exception, words: str) -> None:
    respx.route().mock(side_effect=thrown)
    with pytest.raises(LiteGenConnectionError) as exc:
        both(lambda c: c.keys.get("k1"), max_retries=0)
    assert words in str(exc.value)
    assert exc.value.__cause__ is thrown


MAY_BE_MADE = re.compile(r"\. It may still be made there, and billed: its row is in `logs\.list\(\)`\.$")


@respx.mock
@pytest.mark.parametrize("thrown", [
    httpx.RemoteProtocolError("Server disconnected without sending a response."), httpx.ReadError("[Errno 54] Connection reset by peer"), httpx.WriteError("")
], ids=repr)
@pytest.mark.parametrize("family", ["images", "videos"])
def test_a_billed_request_that_was_cut_off_may_be_made_all_the_same(both: Both, thrown: Exception, family: str) -> None:
    respx.route().mock(side_effect=thrown)
    with pytest.raises(LiteGenConnectionError, match=r"^The connection to LiteGen at http://localhost:4000 was cut: ") as exc:
        both(lambda c: getattr(c, family).generate(model="m", prompt="x"))
    assert MAY_BE_MADE.search(str(exc.value)), str(exc.value)
    with pytest.raises(LiteGenConnectionError) as read:
        both(lambda c: c.keys.get("k1"), max_retries=0)
    assert "billed" not in str(read.value)


@respx.mock
@pytest.mark.parametrize(("thrown", "error", "words"), [
    (httpx.ConnectError("[Errno 61] Connection refused"), LiteGenConnectionError, "Connection refused"),
    # It never got there, so there is nothing to wait for or to pay.
    (httpx.ConnectTimeout("timed out"), LiteGenTimeoutError, "within 690 s (`timeout`)"),
    (httpx.PoolTimeout(""), LiteGenTimeoutError, "within 690 s (`timeout`)"),
], ids=repr)
def test_a_billed_request_that_never_got_there_is_not_made(both: Both, thrown: Exception, error: type[Exception], words: str) -> None:
    respx.route().mock(side_effect=thrown)
    with pytest.raises(error, match=r"^Can't reach LiteGen at http://localhost:4000 \(`base_url`\): ") as exc:
        both(lambda c: c.images.generate(model="m", prompt="x"))
    assert words in str(exc.value) and "billed" not in str(exc.value)


def test_a_real_connection_that_is_cut_once_the_request_is_there_says_so(both: Both) -> None:
    def take_and_hang_up(listening: socket.socket) -> None:
        connection, _ = listening.accept()
        connection.recv(65536)
        connection.close()

    with socket.create_server(("127.0.0.1", 0)) as listening:
        server = threading.Thread(target=take_and_hang_up, args=(listening,))
        server.start()
        with pytest.raises(LiteGenConnectionError, match="was cut: ") as exc:
            both(lambda c: c.images.generate(model="m", prompt="x"), base_url=f"http://127.0.0.1:{listening.getsockname()[1]}")
        server.join()
    assert MAY_BE_MADE.search(str(exc.value)), str(exc.value)


@respx.mock
@pytest.mark.parametrize("status", [502, 504, 524])
def test_a_proxy_that_gave_up_may_have_passed_on_what_is_billed(both: Both, status: int) -> None:
    page = httpx.Response(status, html="<html><h1>Gave up</h1></html>")
    respx.route().mock(return_value=page)
    with pytest.raises(LiteGenAPIError) as exc:
        both(lambda c: c.images.generate(model="m", prompt="x"))
    assert exc.value.status == status
    assert str(exc.value).startswith(f"HTTP {status}")
    assert str(exc.value).endswith("If the request arrived, it may still be made there, and billed: its row is in `logs.list()`.")
    with pytest.raises(LiteGenAPIError) as read:
        both(lambda c: c.keys.get("k1"), max_retries=0)
    assert "billed" not in str(read.value)
    # litegen itself says what became of the request, and a proxy at its own limits passes nothing on.
    for answer, words in (
        (httpx.Response(504, json={"error": {"message": "fal did not answer in time", "type": "vendor_error", "code": "vendor_timeout"}}), "fal did not answer in time"),
        (httpx.Response(503, text=""), "HTTP 503 Service Unavailable"),
    ):
        respx.route().mock(return_value=answer)
        with pytest.raises(LiteGenAPIError) as other:
            both(lambda c: c.images.generate(model="m", prompt="x"))
        assert str(other.value) == words


# ─── An address that answers, and isn't the API's ────────────────────────────

PAGE = '<!doctype html><html><body><div id="root"></div></body></html>'


@respx.mock
@pytest.mark.parametrize("read", [
    lambda c: c.models.list(),
    lambda c: c.generations.list(),
    lambda c: c.generations.iterate(),
    lambda c: c.keys.list(),
    lambda c: c.keys.current(),
    lambda c: c.images.generate(model="m", prompt="x"),
    lambda c: c.videos.generate(model="m", prompt="x"),
    lambda c: c.images.wait_for_completion("i1", interval=0),
    lambda c: c.health.check(),
    lambda c: c.logs.export_csv(),
    lambda c: c.audit.export_csv(),
], ids=["models.list", "generations.list", "generations.iterate", "keys.list", "keys.current", "images.generate", "videos.generate",
        "images.wait_for_completion", "health.check", "logs.export_csv", "audit.export_csv"])
def test_a_web_page_is_no_answer_of_litegens(both: Both, read: Callable[[Any], Any]) -> None:
    route = respx.route().mock(return_value=httpx.Response(200, html=PAGE))
    with pytest.raises(LiteGenError, match=r"web page.*http://gw \(`base_url`\).*dashboard's.*/api") as exc:
        both(read, base_url="http://gw", max_retries=3)
    assert not isinstance(exc.value, (LiteGenAPIError, LiteGenConnectionError))
    assert route.call_count == 1, "it says the same however often it is asked"


@respx.mock
def test_other_text_that_is_no_json_is_shown(both: Both) -> None:
    for answer in (httpx.Response(200, text="It works!"), httpx.Response(200, text="It works!", headers={"content-type": "application/json"})):
        respx.route().mock(return_value=answer)
        with pytest.raises(LiteGenError, match="It works!") as exc:
            both(lambda c: c.models.list())
        assert "web page" not in str(exc.value)


@respx.mock
def test_a_file_is_what_it_is_and_no_answer_stays_none(both: Both) -> None:
    respx.route().mock(return_value=httpx.Response(200, html=PAGE))
    assert both(lambda c: c.generations.download_asset("g1", 0)) == PAGE.encode()
    assert both(lambda c: c.models3d.convert(b"glTF", from_format="glb", to_format="stl"))["content"] == PAGE.encode()
    respx.route().mock(return_value=httpx.Response(200, json={"asset": {"version": "2.0"}}))
    assert both(lambda c: c.generations.download_asset("g1", 0)) == b'{"asset":{"version":"2.0"}}', "a glTF, say, and not parsed"
    respx.route().mock(return_value=httpx.Response(200, text="id,model\n", headers={"content-type": "text/csv"}))
    assert both(lambda c: c.logs.export_csv()) == b"id,model\n"
    respx.route().mock(return_value=httpx.Response(204))
    assert both(lambda c: c.account.revoke_session("s1")) is None


@respx.mock
@pytest.mark.parametrize("answer", [httpx.Response(405), httpx.Response(404, html="<html><h1>404</h1></html>")], ids=["405", "404"])
def test_a_refusal_that_is_not_litegens_names_the_address(both: Both, answer: httpx.Response) -> None:
    respx.route().mock(return_value=answer)
    with pytest.raises(LiteGenAPIError, match=rf"^HTTP {answer.status_code} .*http://gw \(`base_url`\).*dashboard's.*/api") as exc:
        both(lambda c: c.images.generate(model="m", prompt="x"), base_url="http://gw")
    assert exc.value.status == answer.status_code
    respx.route().mock(return_value=httpx.Response(404, json={"error": {"type": "not_found", "code": "key_not_found", "message": "No such key."}}))
    with pytest.raises(LiteGenAPIError, match=r"^No such key\.$"):
        both(lambda c: c.keys.get("k1"))


@respx.mock
def test_the_address_is_not_blamed_for_a_buckets_refusal(both: Both) -> None:
    respx.route(host="gw").mock(return_value=httpx.Response(307, headers={"location": "https://bucket.example/a/file.png?signature=s"}))
    respx.route(host="bucket.example").mock(return_value=httpx.Response(404, text="<Code>NoSuchKey</Code>"))
    with pytest.raises(LiteGenAPIError, match=r"^<Code>NoSuchKey</Code>$"):
        both(lambda c: c.generations.download_asset("g1", 0), base_url="http://gw")


def test_a_header_no_request_can_carry_is_the_callers_mistake_and_no_lost_connection(both: Both) -> None:
    with socket.create_server(("127.0.0.1", 0)) as listening:
        base_url = f"http://127.0.0.1:{listening.getsockname()[1]}"
        with pytest.raises(httpx.LocalProtocolError, match="Illegal header value"):
            both(lambda c: c.images.generate(model="m", prompt="x", extra_headers={"x-name": "a\nb"}), base_url=base_url, max_retries=3)


@respx.mock
def test_a_video_job_has_its_id_as_a_3d_one_has(both: Both) -> None:
    respx.route().mock(return_value=httpx.Response(200, json={"id": "vid-9", "status": "processing"}))
    job_id: Any = both(lambda c: c.videos.generate(model="m", prompt="x").id if both.kind == "sync" else c.videos.generate(model="m", prompt="x").id())
    assert job_id == "vid-9"
