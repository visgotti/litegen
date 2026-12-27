"""Checking that a webhook came from litegen."""
from __future__ import annotations

import hashlib
import hmac
import re


def verify_webhook(body: bytes | str, signature: str | None, api_key: str) -> bool:
    """Whether a webhook was signed for this API key: ``body`` is the request's
    raw body, ``signature`` its ``X-Litegen-Signature`` header and ``api_key``
    the key whose ``webhook_url`` it was sent to::

        if not verify_webhook(request.body, request.headers.get("X-Litegen-Signature"), api_key):
            return Response(status_code=401)

    Pass the body as it arrived, before anything parses it: JSON written again
    is other bytes. After a ``keys.rotate`` webhooks are signed with the new key.
    With an empty ``api_key`` every webhook is ``False``.

    The header is ``sha256=`` and the HMAC-SHA256 of the body in hex, keyed with
    the SHA-256 of the API key in hex. The comparison takes the same time
    whatever the header holds.
    """
    given = re.fullmatch(r"sha256=([0-9a-f]{64})", signature or "", re.IGNORECASE)
    if given is None or not api_key:  # anybody can sign for an empty key
        return False
    secret = hashlib.sha256(api_key.encode()).hexdigest().encode()
    raw = body.encode() if isinstance(body, str) else body
    return hmac.compare_digest(given[1].lower(), hmac.new(secret, raw, hashlib.sha256).hexdigest())
