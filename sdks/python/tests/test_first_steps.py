"""What somebody meets in the first minutes: the address, a server that isn't
there, and names a type checker knows."""
from __future__ import annotations

import socket
from typing import Any

import httpx
import pytest
import respx

from litegen import LiteGenConnectionError, LiteGenError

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
