"""Static types for what the clients take and answer.

Annotations only: ``TypedDict``\\ s and ``Literal`` aliases. The client returns
the plain ``dict`` that ``resp.json()`` produced, and nothing here parses,
validates or converts anything at runtime. A type checker (mypy, pyright) uses
them to catch a misspelled key or an impossible enum value before the request
leaves the process.

Everything the API's document describes comes from it by
``sdks/scripts/python-types.py`` (``_schemas.py``). What the SDK adds of its own
is written here. A key marked ``NotRequired`` may be absent from an answer,
which is different from being ``None``: the server omits ``assets`` entirely
while a job is in flight, so read it with ``.get("assets", [])``.

Why these and not the generated attrs classes in ``litegen._generated``: those
are objects with their own ``from_dict``/``to_dict``, while this client hands
back dicts — and a TypedDict *is* a dict to every caller at runtime.

No ``from __future__ import annotations`` here, deliberately. ``TypedDict``
computes ``__required_keys__`` from the annotations when the class is created,
and string annotations hide ``Required[...]``/``NotRequired[...]`` from that
computation (the ``typing`` docs say as much under ``__required_keys__``).
"""
from typing_extensions import Literal, TypedDict

from ._schemas import *
from ._schemas import GenerationStatus, MediaType, Model3dFormat

Direction = Literal["south", "south-east", "east", "north-east", "north", "north-west", "west", "south-west"]
"""A facing of a ``directions`` request, clockwise from towards the viewer."""


LoggedStatus = Literal["pending", "completed", "failed", "cancelled"]
"""How a logged request ended, or ``"pending"`` for as long as it hasn't."""


class RateLimit(TypedDict):
    """``X-RateLimit-*``, sent for a key with a requests-per-minute limit."""

    limit: int
    remaining: int
    reset_at: int | None
    """Unix seconds when the window resets."""


class ResponseMeta(TypedDict):
    """What :func:`litegen.response_meta` reads off a response's headers."""

    dropped_params: list[str]
    """``X-Litegen-Dropped-Params``: what ``strict: false`` dropped instead of
    refusing, by name, and a last ``+N more`` when there were more than the
    header lists."""
    rate_limit: RateLimit | None
    idempotent_replayed: bool
    """``Idempotent-Replayed: true``: the stored first answer to this ``Idempotency-Key``, billed nothing."""
    retry_after: float | None
    """``Retry-After``, in seconds (a 429 or 503)."""
    request_id: str | None
    """``X-Request-Id``: this request's id, which every line the server logged
    about it carries."""


class LogFilters(TypedDict, total=False):
    """What narrows ``logs.list``, ``logs.iterate`` and ``logs.export_csv``."""

    id: str | None
    """One request, by its id: the generation's, when it made one."""
    model: str | None
    provider: str | None
    status: LoggedStatus | None
    media_type: MediaType | None
    key_id: str | None
    """The requests of one API key, …"""
    user_id: str | None
    """… of one person, …"""
    end_user: str | None
    """… or for one of your customers (``end_user=`` of the call)."""
    tag: str | None
    """Only requests with this tag."""
    from_: str | None
    """The beginning: a day (``YYYY-MM-DD``) or a time (RFC 3339), included."""
    to: str | None
    """The end, included: the whole of that day."""
    org_id: str | None
    """The master key only: the organization whose requests to read."""


class GenerationFilters(TypedDict, total=False):
    """What narrows ``generations.list`` and ``generations.iterate``."""

    status: GenerationStatus | None
    media_type: MediaType | None
    model: str | None
    key_id: str | None
    user_id: str | None
    """What this person made, signed in or with a key of theirs, by their account's id."""
    end_user: str | None
    """One of your customers (``end_user=`` of the call that made it)."""
    tag: str | None
    """Only what was made with this tag."""
    from_: str | None
    """The beginning: a day (``YYYY-MM-DD``) or a time (RFC 3339), included."""
    to: str | None
    """The end, included: the whole of that day."""
    org_id: str | None
    """The master key only: the organization whose generations to read."""


class AuditFilters(TypedDict, total=False):
    """What narrows ``audit.list``, ``audit.iterate`` and ``audit.export_csv``."""

    actor: str | None
    """Who did it: a person's e-mail address, or an API key's id."""
    actor_key_id: str | None
    action: str | None
    """What was done: ``"key.create"``."""
    target_id: str | None
    """What it was done to, by its id: a key, an application, a person."""
    from_: str | None
    """The beginning: a day (``YYYY-MM-DD``) or a time (RFC 3339), included."""
    to: str | None
    """The end, included: the whole of that day."""
    org_id: str | None
    """The master key only: the organization whose entries to read. Without it,
    the hosted master key reads the entries filed under none."""


class SpendFilters(TypedDict, total=False):
    """What narrows ``spend.report``, ``spend.logs`` and ``spend.iterate_logs``."""

    from_: str | None
    """The beginning: a day (``YYYY-MM-DD``) or a time (RFC 3339), included."""
    to: str | None
    """The end, included: the whole of that day."""
    org_id: str | None
    """The master key only: another organization."""
    app_id: str | None
    key_id: str | None
    user_id: str | None
    end_user: str | None
    model: str | None
    provider: str | None
    tag: str | None
    status: LoggedStatus | None


class SpendLogFilters(SpendFilters, total=False):
    """What narrows ``spend.logs`` and ``spend.iterate_logs``."""

    id: str | None
    """One request, by its id."""


class Model3dConversion(TypedDict):
    """What ``models3d.convert()`` returns. Built by the SDK from the response's
    bytes and headers — not a wire schema."""

    content: bytes
    """The converted file."""
    content_type: str
    """Its media type, as the server sent it (e.g. ``"model/obj"``, or
    ``"application/zip"`` with ``package="zip"``)."""
    filename: str
    """A file name for it: the server's Content-Disposition (``model.<to>``, or
    ``model.<to>.zip`` with ``package="zip"``)."""
    format: Model3dFormat
    """The container it is in — the ``to_format`` that was asked for."""
    losses: list[str]
    """What this file lost on the way to the target container (e.g.
    ``["materials", "uvs"]``), from the ``X-Litegen-Conversion-Losses`` header.
    Worked out from the input's content, not the format pair; ``[]`` when
    nothing was lost. Known kinds: animation, skins, morph_targets, normals,
    uvs, vertex_colors, textures, image_formats, materials, alpha, hierarchy,
    meshes, texture_sampling, texture_transforms, geometry, lights, cameras,
    points, lines — a kind added later passes through as-is."""
    warnings: list[str]
    """What reading the input itself dropped or approximated, in prose, from the
    ``X-Litegen-Conversion-Warnings`` header (split on ``"; "``): a material
    library or texture the upload could not include, cubic and NURBS curves, an
    FBX animation layer. Non-ASCII characters arrive as ``?``; ``[]`` when the
    reader had nothing to say."""
