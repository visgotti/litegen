# Uploads: a file from the caller's machine as an input

Date: 2026-12-23. Asked for as "let an agent edit a picture from your laptop (uploads for MCP)".

## Why

An agent on `/mcp` can edit an image litegen made (`type: generation`) or one with a public URL
(`type: url`). It can't use a picture on the user's disk. Its only way would be base64 in a tool
argument, which means the model reads and retypes every byte: Sanity measured 161,000 tokens for one
178 KB image ([their account of half a million agent uploads][sanity]).

## Approaches

1. **A one-use upload link (chosen).** A tool returns a signed link on litegen's own address. The agent
   sends the raw file there from its shell (`curl -T`), and passes the upload's id as a reference. It
   works in every client that has a shell, needs no extra sign-in, and works where an agent may reach
   only the MCP server's host. It is also a plain HTTP API, so the SDKs get it too.
2. **The MCP files extension** (`io.modelcontextprotocol/files`). The client would move the bytes itself,
   with no shell. It is an experimental draft for protocol revision 2026-07-28 with breaking changes
   expected, and [Claude uses it only with connectors in its directory][claude], never with a server a
   user adds by URL. Worth adding when it settles: its upload target can be this same link.
3. **litegen reads a path** the agent names. Only works when litegen runs on the user's machine, and
   would let any caller read the server's disk unless every folder is listed first.

## What it does

- `POST /v1/uploads` (scope `generate`, as a generation) answers `id`, `upload_url`, when the link
  stops working (15 minutes) and `max_bytes`. Nothing is stored yet.
- `PUT {upload_url}` takes the file as the raw body: no JSON, base64 or multipart. The link is its own
  permission and works once. The answer says what the file is (`kind`, `content_type`, `format`, an
  image's size), when litegen deletes it, and the `reference` to use it by.
- `{"type": "upload", "value": "<id>"}` is then an input anywhere a file goes: `reference_images`,
  `source_video`, `source_model`. A clip or a mesh names its `format`, as a URL does.
- What could never be used is refused as it arrives, saying what to send instead, and leaves the link
  good: an image format no model takes (a phone's HEIC, AVIF, TIFF) with the command that converts it,
  and a form (`curl -F`) with the command that sends the file itself.
- litegen deletes the file 24 hours after it arrived.

MCP: `create_upload` returns the link with the exact command to run and the reference to pass next, as
fields of its data: a client may show its model the data alone (Claude Code does), without the text beside it.
The `PUT` is excluded from the tools: its bytes must not pass through one. `segment_image` takes
`image_upload_id`.

## How it stays safe

- **Whose it is.** The stored key holds the caller's app (or its org, or the platform) and the upload's
  id, and a reference is looked up under the caller's own. Another app's id finds nothing and gets the
  same 404 as one that never existed.
- **The link** is an HMAC, by the key that signs litegen's other links, over the tenant, the id and the
  expiry. The id is a random UUID.
- **Space.** An app holds at most 2 GiB of uploads at once. Without a cap, anyone who can sign up could
  fill the disk for free, since an upload costs nothing.
- **Size.** 20 MiB for an image (what a URL reference may be) and 256 MiB for anything else (what a
  source may be), counted as the bytes arrive. The body goes to a spool file, never to memory.
- **Never served.** The file is only read back as an input. No route serves the uploads prefix.
- **Always deleted.** Before the first byte, one row in the deferred-deletion queue
  (`tenant_file_deletions`) records the file, its size and when to delete it. That row is the
  reservation, the one-use mark and the clean-up in one, so a crash at any point leaves nothing behind:
  the queue's worker deletes what is due, on litegen's disk or in S3, and retries. Deleting the app or
  org makes its uploads due at once.

An upload always goes to litegen's own store, never to an app's own bucket: it is litegen's temporary
file, and litegen can only promise to delete from its own store. An app that keeps no outputs can still
upload; the 24 hours are the same.

## Left out

- Uploading in parts, and resuming. A file of 256 MiB in one request is enough for every model carried.
- A listing, a status call and a delete call. The `PUT` answers everything an agent asks next.
- Using an upload from another app of the same org.

[sanity]: https://www.sanity.io/engineering/what-half-a-million-agent-uploads-taught-us-about-files-in-mcp
[claude]: https://claude.com/docs/connectors/building/files.md
