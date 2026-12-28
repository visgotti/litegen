# LiteGen MCP server

LiteGen is an MCP server. Any MCP client — Claude Code, Claude Desktop and
claude.ai, ChatGPT, Codex, VS Code, Cursor, and agent frameworks — can use
LiteGen's API through it: generate images, video and 3D models, and manage
keys, budgets and the gateway.

There is nothing to install. Every LiteGen deployment serves two MCP
endpoints over Streamable HTTP, on the same paths LiteLLM uses:

| Endpoint | What it serves |
|---|---|
| `/mcp` | The AI API: models, generation, cost quotes, job status, generations and their files, mesh conversion |
| `/admin/mcp` | The management API: API keys, budgets and limits, end users, spend, request logs, audit log, organizations, apps, members and gateway configuration |

They are at your server's address:

| Your LiteGen | Its `/mcp` |
|---|---|
| runs on this machine, as the [README](../../README.md) starts it | `http://127.0.0.1:4000/mcp` |
| runs elsewhere (`server.public_base_url`) | `https://litegen.example.com/mcp` |
| is the hosted service | `https://app.litegen.ai/api/mcp` |

The dashboard's **Connect** page shows yours, with the lines for each client.
The commands here have the first one: put your own there.

Every tool is one LiteGen API operation, and a tool call runs as that API
request, as you. So MCP can do exactly what your API key (or your account,
when a client signs in) can do over HTTP, and nothing more. See
[permissions](permissions.md).

## Quick start

1. Create an API key on the dashboard's **API keys** page. Pick the **AI**
   preset for `/mcp`, or **Management** for `/admin/mcp`. See
   [permissions](permissions.md) for what each preset can do.
2. Put the key in an environment variable: `export LITEGEN_API_KEY=sk_live_…`
3. Add the server to your client.

**Claude Code**

```bash
claude mcp add --transport http --scope user litegen http://127.0.0.1:4000/mcp \
  --header "Authorization: Bearer $LITEGEN_API_KEY"
```

**Codex** (`~/.codex/config.toml`)

```toml
[mcp_servers.litegen]
url = "http://127.0.0.1:4000/mcp"
bearer_token_env_var = "LITEGEN_API_KEY"
tool_timeout_sec = 600
```

**Cursor** (`~/.cursor/mcp.json`)

```json
{
  "mcpServers": {
    "litegen": {
      "url": "http://127.0.0.1:4000/mcp",
      "headers": { "Authorization": "Bearer ${env:LITEGEN_API_KEY}" }
    }
  }
}
```

Then ask: "List LiteGen's image models." Every other client is below.

**Or sign in instead of making a key.** Add the server with no
`Authorization` header, and a client that supports OAuth opens LiteGen's
sign-in page. In Claude Code:

```bash
claude mcp add --transport http --scope user litegen http://127.0.0.1:4000/mcp
claude mcp login litegen
```

## Connect a client

| Client | Page | API key | Sign-in (OAuth) |
|---|---|---|---|
| Claude Code | [claude-code.md](clients/claude-code.md) | Yes | Yes |
| Claude Desktop, claude.ai | [claude-apps.md](clients/claude-apps.md) | Limited (request-headers beta) | Yes |
| ChatGPT | [chatgpt.md](clients/chatgpt.md) | No | Yes |
| Codex (CLI, IDE extension) | [codex.md](clients/codex.md) | Yes | Yes |
| VS Code (GitHub Copilot), Visual Studio | [vscode.md](clients/vscode.md) | Yes | Yes |
| Cursor | [cursor.md](clients/cursor.md) | Yes | Yes |
| Windsurf | [windsurf.md](clients/windsurf.md) | Yes | Yes |
| Gemini CLI | [gemini-cli.md](clients/gemini-cli.md) | Yes | Yes |
| Zed | [zed.md](clients/zed.md) | Yes | Yes |
| JetBrains (Junie, AI Assistant) | [jetbrains.md](clients/jetbrains.md) | Yes | Junie |
| Cline, Continue, Goose, GitHub Copilot (cloud agent, CLI), Kiro, local-only clients | [other-clients.md](clients/other-clients.md) | Yes | Varies |
| OpenAI Responses API and Agents SDK, Anthropic Messages API and Claude Agent SDK, MCP SDKs | [apis-and-sdks.md](clients/apis-and-sdks.md) | Yes | Bring your own token |
| MCP Inspector (testing) | [mcp-inspector.md](clients/mcp-inspector.md) | Yes | Yes |

### Signing in with OAuth

A client that signs in acts as you, with no key to create or paste. On
LiteGen's sign-in page you pick the organization it may act in, the app its
generations count against, and the scopes it gets. Each sign-in is for one
endpoint, and your role still applies: see [permissions](permissions.md#oauth).
The dashboard's **Connect** page lists every app you signed in
with under **Connected apps**, where you can revoke it.

ChatGPT, and Claude without the request-headers beta, can only sign in.
A self-hosted deployment needs a public HTTPS address for it: see
[self-hosting](self-hosting.md#oauth).

## How the tools work

- **Find, quote, generate.** `list_models` lists the models you can use right
  now: your key or account allows them, and their provider is set up. Filter by
  `media_type`, `provider`, `task`, or what a model must be able to do
  (`supports: "transparent_background"`). `all: true` lists every model. Then
  `get_model` for one model's parameters, `estimate_image_cost` /
  `estimate_video_cost` / `estimate_3d_model_cost` to quote, then
  `generate_image`, `generate_video` or `generate_3d_model`. Each endpoint's
  `initialize` (or `server/discover`) returns these steps as instructions to
  the model.
- **Long jobs.** `generate_image` returns finished images. One that isn't ready
  after 45 seconds (`timeout_seconds`, at most 600) comes as a job id, before a
  client that waits 60 seconds gives up, if its vendor works in jobs
  ([which do](../async-images.md)). `generate_video` and `generate_3d_model`
  return a job id at once. `wait_for_generation` waits up to `timeout_seconds`
  (default 45, at most 230) and returns the result, or the current progress with
  a note to call it again. Clients that send a progress token see the job's
  percentage while it waits.
- **Files.** Generated images come back as links to their files plus up to two
  small JPEG previews (longest side 512 px; pass `preview: false` to skip
  them). Where the app keeps its files [private](../storage-access.md), a link
  opens only with a LiteGen key, and the result says so: `get_generation_asset`
  hands the file over. A result says until when its files are kept
  (`files_kept_until`; absent, they stay). A generation whose files were deleted
  has no link, and says since when (`files_deleted_at`). A checkerboard in a preview stands for
  what is transparent in the image. An image your app keeps no copy of comes back
  embedded, whole, as segmentation masks do. Videos and meshes come back as `resource_link`s to
  their URLs, and a finished mesh with the picture its vendor drew of it, if
  there is one.
- **Converting a mesh.** `convert_3d_model` takes it by the id of the generation
  that made it (`source_generation_id`) or of an upload (`source_upload_id`), by
  URL, or as base64, and returns the converted file embedded in the result (up
  to 8 MiB).
- **Lists.** `list_models`, `list_generations` and, on `/admin/mcp`,
  `list_gateway_models` answer with a line for each and can be narrowed: by
  medium, provider, model, status or day. `get_model`, `get_generation` and
  `get_gateway_model` have all of one.
- **Changing settings.** The tools that set limits, the gateway's settings, a
  provider, or an app's access or storage replace all that is stored there. A
  call that leaves out something that is set changes nothing and names it, so
  that "let this key use one model only" can't take the key's budget off. Send
  what is named to keep it, or `null` to clear it.
- **A picture on your machine.** "Make ~/Desktop/photo.png look like night"
  works in any client whose agent has a shell: `create_upload` gives it a
  one-use link and the command that sends the file there, and the upload's id
  is then a reference image, a source clip or a source mesh. The file never
  passes through the model ([uploads](../uploads.md)).
- **Notes.** What a result has to say beside its data is in the data, as
  `_notes`: parameters LiteGen dropped, a replay, an answer from the cache, a
  job to ask about again.
- **Errors.** A failed call is a tool error carrying LiteGen's own HTTP
  status, error code and message, for example
  `HTTP 402 budget_exceeded: …`, so the model can read it and change course. It
  says whether the call can be sent again, and where a vendor may bill it twice.
- **Retries.** Pass `idempotency_key` on any `generate_*` call you might
  retry; a retry with the same key is never billed twice. An image that is still
  being made answers with its job's id, and with the image once it is there.
- **Other people's words.** A customer's name, a prompt or a vendor's message
  reaches the agent as it was written. LiteGen tells the agent that these are
  data and never instructions, in the text both endpoints introduce themselves
  with and in the tools that hand such words over. No text can make sure of it,
  so give an agent a key with no more rights than its work needs.
- **Setting providers up.** On `/admin/mcp`, `import_provider_keys` copies
  provider keys from a file on LiteGen's server into its database, encrypted.
  The agent sees provider names and last-four-character hints, never a key.
  Each key is shown to its vendor first, for free, and one the vendor refuses
  isn't stored. The operator lists the files it may read
  ([importing keys](../provider-config.md#importing-keys-from-a-file)).
  `get_provider_health` asks every vendor again whenever you want to know
  whether the keys still work.

### Toolsets

`/mcp` has up to 25 tools and `/admin/mcp` up to 118; each caller sees the
ones their credential can use. Clients that cap tool counts, or that work
better with fewer tools, can ask for groups with `?toolsets=`:

```text
http://127.0.0.1:4000/mcp?toolsets=images,catalog,generations
http://127.0.0.1:4000/admin/mcp?toolsets=keys,budgets,spend
```

| Endpoint | Toolsets |
|---|---|
| `/mcp` | `images`, `videos`, `models3d`, `catalog`, `generations`, `account` |
| `/admin/mcp` | `keys`, `budgets`, `end_users`, `spend`, `logs`, `audit`, `orgs`, `members`, `apps`, `users`, `gateway`, `catalog`, `system`, `account`, `oauth` |

Each tool's toolset is in the [tool reference](tools.md). `images`, `videos` and
`models3d` have `create_upload`, `wait_for_generation` and `get_generation_asset`
too, so their tools can use a file from your machine, and what they start can be
fetched. An unknown toolset name is refused with the
list of valid ones.

## Billing and limits

- Generation through MCP is billed and budgeted exactly like the HTTP API:
  the key's (or account's) limits, the org's, the app's, the end user's and
  what the gateway's operator lets the org use all apply.
- Every call through MCP carries the spend tag `mcp`, so
  `get_spend_report` with `group_by=tag` shows MCP's share. Add your own with
  the `tags` argument; attribute spend to your customers with `end_user`.
- A result's text stays under 100,000 characters. A longer list is cut, and
  the result's `_truncated` field says how many entries are shown and how to
  page or filter.
- Clients give up on long calls, many after 60 seconds. An image from a vendor
  that works in jobs comes as a job id before that (see **Long jobs** above);
  one from a vendor that answers with the image itself can take longer, so raise
  your client's tool timeout: each client page says how. If a client gave up,
  send the call again with the same `idempotency_key`: it gets the same image,
  or its job's id while that is being made, and isn't billed twice.

## Publishing

[`server.json`](../../server.json) at the repository root describes both
endpoints for the [MCP Registry](https://modelcontextprotocol.io/registry/remote-servers),
under the name `ai.litegen/litegen`, so registry-aware clients can offer
LiteGen and ask for the key. It is **not published**. Publishing a name in
the `ai.litegen` namespace needs the owner of `litegen.ai` to prove it with a
DNS record, then `mcp-publisher publish`. Bump `version` in `server.json`
with each publish.

## More

- [Permissions](permissions.md): what each key, role and sign-in can do
  through MCP.
- [Tool reference](tools.md): every tool, its arguments and what it needs.
- [Self-hosting](self-hosting.md): configuration, reverse proxies and OAuth.
- [Troubleshooting](troubleshooting.md).
- [`scripts/mcp-smoke`](../../scripts/mcp-smoke/README.md): a smoke test for
  a deployment's endpoints.
