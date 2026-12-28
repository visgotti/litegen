"""``client.uploads``: a file from your machine as an input (docs/uploads.md)."""
from __future__ import annotations

import httpx
import pytest
import respx

from litegen import AsyncLiteGenClient, LiteGenClient

BASE = "http://localhost:4000"
LINK = {
    "id": "0b9c",
    "object": "upload",
    # The server's public address, which this client may not reach it by.
    "upload_url": "https://public.example/api/v1/uploads/0b9c?owner=app%3Aa1&expires=1798048000&signature=ab_c-d",
    "upload_url_expires_at": "2026-12-23T16:20:00Z",
    "max_bytes": 268435456,
}
UPLOAD = {
    "id": "0b9c",
    "object": "upload",
    "kind": "image",
    "content_type": "image/png",
    "format": "png",
    "size_bytes": 4,
    "width": 1,
    "height": 1,
    "expires_at": "2026-12-24T16:05:00Z",
    "reference": {"type": "upload", "value": "0b9c"},
}


def _server() -> tuple[respx.Route, respx.Route]:
    made = respx.post(f"{BASE}/v1/uploads").mock(return_value=httpx.Response(201, json=LINK))
    took = respx.put(f"{BASE}/v1/uploads/0b9c").mock(return_value=httpx.Response(201, json=UPLOAD))
    return made, took


def _check(made: respx.Route, took: respx.Route, body: bytes) -> None:
    assert (made.call_count, took.call_count) == (1, 1)
    sent = took.calls.last.request
    assert sent.content == body, "the raw file"
    assert sent.headers["content-type"] == "application/octet-stream"
    assert sent.url.query == b"owner=app%3Aa1&expires=1798048000&signature=ab_c-d", "the link's own query, untouched"


@respx.mock
@pytest.mark.parametrize("as_path", [False, True])
def test_send_makes_a_link_and_puts_the_raw_file_on_it(tmp_path, as_path):
    photo = tmp_path / "photo.png"
    photo.write_bytes(b"\x89PNG")
    made, took = _server()
    client = LiteGenClient(api_key="sk_test", base_url=BASE)
    assert client.uploads.send(photo if as_path else b"\x89PNG") == UPLOAD
    _check(made, took, b"\x89PNG")


@respx.mock
@pytest.mark.parametrize("file", [bytearray(b"\x89PNG"), memoryview(b"\x89PNG")], ids=["bytearray", "memoryview"])
def test_bytes_may_come_in_any_of_their_types(file):
    made, took = _server()
    assert LiteGenClient(api_key="sk_test", base_url=BASE).uploads.send(file) == UPLOAD
    _check(made, took, b"\x89PNG")


@respx.mock
def test_create_and_put_are_the_two_steps_apart():
    made, took = _server()
    client = LiteGenClient(api_key="sk_test", base_url=BASE)
    link = client.uploads.create()
    assert link == LINK and not took.called
    assert client.uploads.put(link, b"file") == UPLOAD
    _check(made, took, b"file")


@respx.mock
@pytest.mark.asyncio
async def test_the_async_client_sends_the_same(tmp_path):
    photo = tmp_path / "photo.png"
    photo.write_bytes(b"\x89PNG")
    made, took = _server()
    async with AsyncLiteGenClient(api_key="sk_test", base_url=BASE) as client:
        assert await client.uploads.send(photo) == UPLOAD
    _check(made, took, b"\x89PNG")
