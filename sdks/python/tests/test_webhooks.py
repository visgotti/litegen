"""``verify_webhook``: whether a webhook really came from this key's litegen."""
from __future__ import annotations

import hashlib
import hmac
import json
from pathlib import Path

import pytest

from litegen import verify_webhook

# The same cases as the TypeScript SDK's test, so the two can't disagree.
VECTORS = json.loads((Path(__file__).resolve().parents[2] / "webhook-signatures.json").read_text())


@pytest.mark.parametrize("case", VECTORS["cases"], ids=[c["name"] for c in VECTORS["cases"]])
def test_the_shared_cases(case: dict) -> None:
    assert verify_webhook(case["body"].encode(), case["signature"], case["api_key"]) is case["valid"]
    # The body as text is the same body.
    assert verify_webhook(case["body"], case["signature"], case["api_key"]) is case["valid"]


def test_the_secret_is_the_hash_of_the_key_as_the_server_stores_it() -> None:
    # litegen-core/src/proxy/webhook.rs: HMAC-SHA256 of the raw body, keyed with
    # the key's stored `key_hash`, the SHA-256 of the API key in hex.
    body, api_key = b'{"id":"vid-1"}', "sk_live_example"
    stored = hashlib.sha256(api_key.encode()).hexdigest()
    signature = "sha256=" + hmac.new(stored.encode(), body, hashlib.sha256).hexdigest()
    assert verify_webhook(body, signature, api_key)
    assert not verify_webhook(body + b" ", signature, api_key)


def test_a_missing_header_is_not_a_signature() -> None:
    assert not verify_webhook(b"{}", None, "sk_live_example")


def test_nothing_is_signed_for_an_empty_key() -> None:
    # Anybody can compute this one.
    secret = hashlib.sha256(b"").hexdigest().encode()
    assert not verify_webhook(b"{}", "sha256=" + hmac.new(secret, b"{}", hashlib.sha256).hexdigest(), "")
