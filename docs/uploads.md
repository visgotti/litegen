# Uploads: use a file from your machine

A reference image, a source clip or a source mesh can be a file on your own disk. Send it to LiteGen
through a one-use link, then name it by its id. This is how an agent edits a picture on your laptop: the
file goes straight from your shell to LiteGen, and never through the model.

```bash
# 1. A link. Nothing is stored yet.
curl -X POST https://app.litegen.ai/api/v1/uploads -H "Authorization: Bearer $LITEGEN_API_KEY"
# {"id":"0b9c…","object":"upload","upload_url":"https://app.litegen.ai/api/v1/uploads/0b9c…?owner=…",
#  "upload_url_expires_at":"…","max_bytes":268435456}

# 2. The file, raw: no JSON, no base64, no multipart, and no key. The link is the permission.
curl --fail-with-body -T photo.png "$UPLOAD_URL"
# {"id":"0b9c…","kind":"image","content_type":"image/png","size_bytes":183221,"width":1024,"height":768,
#  "expires_at":"…","reference":{"type":"upload","value":"0b9c…"}}

# 3. Use it.
curl -X POST https://app.litegen.ai/api/v1/images/generations \
  -H "Authorization: Bearer $LITEGEN_API_KEY" -H "Content-Type: application/json" \
  -d '{"model":"fal/flux-2-pro","prompt":"make it night",
       "reference_images":[{"type":"upload","value":"0b9c…","role":"init"}]}'
```

`{"type": "upload", "value": "<id>"}` works in `reference_images` (images, video and 3D), and as
`source_video` or `source_model`, where it also names the file's `format` (`mp4`, `glb`, `obj`, …). The
answer to step 2 has it when LiteGen can tell. A mesh of several files (an OBJ with its `.mtl` and
textures, a `.gltf` with its `.bin`) goes as one zip of them, and `format` is the mesh's. The same goes for an image's `width` and `height`, which a
busy server may leave out: the upload is as good without.

## In the dashboard

The Playground takes a file wherever a model takes an image, a clip or a mesh. It is sent once, when you
pick it, and named by its id in every run after that, history included, until the 24 hours are over.

## From an agent

On `/mcp`, `create_upload` makes the link and returns the command to run. An agent with a shell (Claude
Code, Codex, Cursor, Gemini CLI) runs it and carries on; ask it to "make ~/Desktop/photo.png look like
night" and it does the rest. `segment_image` takes the id as `image_upload_id`. An agent without a shell
can give you the command, or use a public URL instead.

## In the request itself

A reference image can also travel in the generation request. Send
`multipart/form-data` instead of JSON: the JSON in a part named `request`, and
each file in a part named by the `value` of a reference of type `blob`.

```bash
curl https://app.litegen.ai/api/v1/images/generations \
  -H "Authorization: Bearer $LITEGEN_API_KEY" \
  -F 'request={"model":"openai/gpt-image-2.6-flare","prompt":"make it night","reference_images":[{"type":"blob","value":"photo","role":"init"}]};type=application/json' \
  -F 'photo=@street.png'
```

The whole request may be 25 MiB. The image, video and 3D generation routes and
their cost routes take it. A segmentation takes its image as base64 in its
JSON, and an agent's tool call is always JSON, so an agent uses an upload.

## Limits

| | |
|---|---|
| The link | works once, for 15 minutes. A try that failed (the connection broke, the file was too large) leaves it good for another |
| An image | PNG, JPEG, WebP or GIF, at most 20 MiB. A phone's HEIC is refused (`415 upload_unsupported_image`) with the command that converts it |
| The body | the file itself. A form (`curl -F`) is refused (`415 upload_is_form`): use `curl -T` |
| Any other file | at most 256 MiB. Each model has its own limit too, checked where you use the file: `max_bytes` on its `source_video` or `source_model` in `GET /v1/models/{id}` |
| All the files one request names | half of what the server holds for all of them: about 200 MB together on a machine with 2 GB of memory, 800 MB with 8 ([Memory](gateway-settings.md#memory)). A file counts each time it is named, an image as base64 (a third larger). Past that: `422 source_too_large`, and the message says how much it is. One file alone is always taken |
| All your app's uploads at once | 2 GiB (`429 uploads_full`) |
| How long LiteGen keeps it | 24 hours from when it was sent |

## Who can use it

Only the app whose key made the link. To any other key the id doesn't exist. No route serves the file
back: LiteGen reads it only as an input, and sends it to the vendor of the model you use it with.

The file is kept in LiteGen's own store, never in an app's own bucket, and also for an app that keeps no
outputs. It is deleted after 24 hours, or at once with its app or org
([storage](storage-access.md#retention-and-deleting)).

## Running LiteGen yourself

- The link starts with `server.public_base_url`. Set it when LiteGen is behind a proxy, or the link points
  at the wrong address.
- Let the proxy pass a 256 MiB body on `/v1/uploads/`, unbuffered. nginx's default is 1 MiB:
  [an example](mcp/self-hosting.md#behind-a-reverse-proxy). Caddy has no limit.
- With several instances, use S3 (`image_storage`), as for everything else LiteGen keeps: on local disks,
  only the instance that took a file can read it.
- A body must arrive whole within `server.request_body_timeout_secs` (300 s).
