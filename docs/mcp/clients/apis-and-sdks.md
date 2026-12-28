# APIs and SDKs

Use LiteGen's MCP server from code: OpenAI's Responses API and Agents SDK,
Anthropic's Messages API and Claude Agent SDK, and the official MCP SDKs.
Each one sends LiteGen API keys as `Authorization: Bearer …`. To act for
the people using your app instead, see [OAuth](#act-for-a-signed-in-user-oauth).

Every example reads the key from `LITEGEN_API_KEY`, a key with the **AI**
preset from the dashboard's **API keys** page. For the management tools, point
the same code at `/admin/mcp` with a **Management** key. See
[permissions](../permissions.md).

**Your server's address.** The examples have `https://litegen.example.com/mcp`:
put your own there, or `https://app.litegen.ai/api/mcp` on the hosted service.
The OpenAI and Anthropic APIs connect from their own servers, so they need a
LiteGen reachable from the internet over HTTPS. The SDKs connect from wherever
your code runs, so `http://127.0.0.1:4000/mcp` does for a LiteGen on the same
machine.

**Timeouts.** Some image models take a minute or more, and these clients
default to short limits. Each example raises it to ten minutes. `generate_image`
waits 45 seconds itself where the model's vendor works in jobs, and then returns
a job: say how long it may wait with `timeout_seconds` (at most 600), or go on
with the job. Video and 3D generations return a job at once. Pass a job's `id`
to `wait_for_generation`, which waits up to its own `timeout_seconds` (default
45, at most 230) and returns the result or the progress so far.

**Fewer tools.** Each example can narrow the tool list: ask LiteGen for
[toolsets](../README.md#toolsets) in the URL
(`https://litegen.example.com/mcp?toolsets=images,catalog`), or use the
client's own allowlist, shown below. A list with a tool that generates needs
`wait_for_generation` too: without it, an image that comes as a job is paid for
and out of reach.

## OpenAI Responses API

OpenAI's servers connect to LiteGen and call its tools during the response.
Pass the key in `authorization`; OpenAI does not store it, so send it with
every request.

```python
import os
from openai import OpenAI

client = OpenAI()
response = client.responses.create(
    model="gpt-6-astra",  # any model that supports remote MCP tools
    input="Make a watercolor fox with the cheapest LiteGen image model.",
    tools=[
        {
            "type": "mcp",
            "server_label": "litegen",
            "server_url": "https://litegen.example.com/mcp",
            "authorization": os.environ["LITEGEN_API_KEY"],
            "allowed_tools": ["list_models", "get_model", "estimate_image_cost", "generate_image", "wait_for_generation"],
            "require_approval": "never",
        }
    ],
)
print(response.output_text)
```

By default OpenAI asks for approval (an `mcp_approval_request` output item)
before each call; `"require_approval": "never"` skips that. Keep
`allowed_tools` to what the task needs: every listed tool that generates
spends your budget.

## OpenAI Agents SDK

Python:

```python
import asyncio
import os

from agents import Agent, Runner
from agents.mcp import MCPServerStreamableHttp


async def main():
    async with MCPServerStreamableHttp(
        name="litegen",
        params={
            "url": "https://litegen.example.com/mcp",
            "headers": {"Authorization": f"Bearer {os.environ['LITEGEN_API_KEY']}"},
            "timeout": 30,
            "sse_read_timeout": 600,
        },
        client_session_timeout_seconds=600,
        cache_tools_list=True,
    ) as litegen:
        agent = Agent(name="Artist", instructions="Make images with LiteGen.", mcp_servers=[litegen])
        result = await Runner.run(agent, "List LiteGen's image models.")
        print(result.final_output)


asyncio.run(main())
```

`client_session_timeout_seconds` bounds each tool call and **defaults to 5
seconds**, too short for any generation. To let OpenAI's servers call
LiteGen instead, use `HostedMCPTool` with the Responses API fields above.

TypeScript:

```ts
import { Agent, MCPServerStreamableHttp, run } from "@openai/agents";

const litegen = new MCPServerStreamableHttp({
  name: "litegen",
  url: "https://litegen.example.com/mcp",
  requestInit: { headers: { Authorization: `Bearer ${process.env.LITEGEN_API_KEY}` } },
  timeout: 600_000, // milliseconds per request
  clientSessionTimeoutSeconds: 600,
  cacheToolsList: true,
});
await litegen.connect();
try {
  const agent = new Agent({ name: "Artist", instructions: "Make images with LiteGen.", mcpServers: [litegen] });
  const result = await run(agent, "List LiteGen's image models.");
  console.log(result.finalOutput);
} finally {
  await litegen.close();
}
```

Both SDKs take a `tool_filter` / `toolFilter` to expose a subset of tools.

## Anthropic Messages API (MCP connector)

Anthropic's servers connect to LiteGen and call its tools during the
message. The connector is a beta: send `mcp-client-2025-11-20`.

```python
import os
import anthropic

client = anthropic.Anthropic()
response = client.beta.messages.create(
    model="claude-opus-5-5",
    max_tokens=2000,
    betas=["mcp-client-2025-11-20"],
    messages=[{"role": "user", "content": "List LiteGen's image models."}],
    mcp_servers=[
        {
            "type": "url",
            "url": "https://litegen.example.com/mcp",
            "name": "litegen",
            "authorization_token": os.environ["LITEGEN_API_KEY"],
        }
    ],
    tools=[
        {
            "type": "mcp_toolset",
            "mcp_server_name": "litegen",
            "default_config": {"enabled": False},
            "configs": {
                "list_models": {"enabled": True},
                "get_model": {"enabled": True},
                "estimate_image_cost": {"enabled": True},
                "generate_image": {"enabled": True},
                "wait_for_generation": {"enabled": True},
            },
        }
    ],
)
print(response.content)
```

`authorization_token` is sent as `Authorization: Bearer …`; the connector
cannot send other headers. `default_config: {"enabled": False}` plus
`configs` makes an allowlist; leave both out to enable every tool. The URL
must start with `https://`.

## Claude Agent SDK

The Agent SDK runs Claude Code's agent loop in your process, with the same
MCP support and limits as [Claude Code](claude-code.md).

TypeScript:

```ts
import { query } from "@anthropic-ai/claude-agent-sdk";

for await (const message of query({
  prompt: "List LiteGen's image models.",
  options: {
    mcpServers: {
      litegen: {
        type: "http",
        url: "https://litegen.example.com/mcp",
        headers: { Authorization: `Bearer ${process.env.LITEGEN_API_KEY}` },
      },
    },
    allowedTools: ["mcp__litegen__list_models", "mcp__litegen__get_model"],
    env: { ...process.env, MCP_TOOL_TIMEOUT: "600000" },
  },
})) {
  if (message.type === "result" && message.subtype === "success") console.log(message.result);
}
```

Python:

```python
import asyncio
import os

from claude_agent_sdk import ClaudeAgentOptions, ResultMessage, query


async def main():
    options = ClaudeAgentOptions(
        mcp_servers={
            "litegen": {
                "type": "http",
                "url": "https://litegen.example.com/mcp",
                "headers": {"Authorization": f"Bearer {os.environ['LITEGEN_API_KEY']}"},
            }
        },
        allowed_tools=["mcp__litegen__list_models", "mcp__litegen__get_model"],
    )
    async for message in query(prompt="List LiteGen's image models.", options=options):
        if isinstance(message, ResultMessage) and message.subtype == "success":
            print(message.result)


asyncio.run(main())
```

Tools are named `mcp__litegen__<tool>`. Only the tools in
`allowedTools` / `allowed_tools` run without a permission prompt;
`mcp__litegen__*` allows them all, including the ones that spend your
budget. `MCP_TOOL_TIMEOUT=600000` (milliseconds) in the agent's environment
raises Claude Code's 60-second per-request limit.

## MCP TypeScript SDK

With `@modelcontextprotocol/sdk` (1.x):

```js
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";

const transport = new StreamableHTTPClientTransport(new URL("https://litegen.example.com/mcp"), {
  requestInit: { headers: { Authorization: `Bearer ${process.env.LITEGEN_API_KEY}` } },
});
const client = new Client({ name: "my-app", version: "1.0.0" });
await client.connect(transport);

const { tools } = await client.listTools();
const models = await client.callTool({ name: "list_models", arguments: { media_type: "image" } });
console.log(tools.length, models.structuredContent.data.length);

// Requests time out after 60 s by default; give generation ten minutes, and LiteGen (45 s by default) a little less.
const image = await client.callTool(
  { name: "generate_image", arguments: { model: "<model id from list_models>", prompt: "A red lighthouse at dusk", timeout_seconds: 590 } },
  undefined,
  { timeout: 600_000 },
);
await client.close();
```

Results carry `structuredContent` (LiteGen's JSON response) and the same JSON
as text. A failed call has `isError: true` and text such as
`HTTP 402 budget_exceeded: …`. [`scripts/mcp-smoke`](../../../scripts/mcp-smoke/README.md)
is a runnable version of this.

## MCP Python SDK

With `mcp` 2.x (headers go on the `httpx2` client the transport uses):

```python
import asyncio
import os

import httpx2
from mcp import Client
from mcp.client.streamable_http import streamable_http_client


async def main():
    http = httpx2.AsyncClient(
        headers={"Authorization": f"Bearer {os.environ['LITEGEN_API_KEY']}"},
        timeout=httpx2.Timeout(30, read=600),
    )
    async with http, Client(streamable_http_client("https://litegen.example.com/mcp", http_client=http)) as client:
        tools = await client.list_tools()
        models = await client.call_tool("list_models", {"media_type": "image"})
        print(len(tools.tools), len(models.structured_content["data"]))


asyncio.run(main())
```

`call_tool` takes `read_timeout_seconds=` for a slow generation, and
`progress_callback=` to follow `wait_for_generation`'s progress.

## Act for a signed-in user (OAuth)

An API key acts as itself. To act for each person using your app, with
their own organization and role, have them sign in to LiteGen with OAuth
and send their access token where the examples above send the key. What a
sign-in may do is in [permissions](../permissions.md#oauth).

LiteGen is an OAuth 2.1 authorization server. Its metadata lists every
endpoint: `{origin}/.well-known/oauth-authorization-server` for a server at the
root of its domain, `https://app.litegen.ai/.well-known/oauth-authorization-server/api`
for the hosted service. Your app needs:

- **A client ID.** Register through dynamic client registration (the
  metadata's `registration_endpoint`), or use the HTTPS URL of a client ID
  metadata document you host. A server-side app that can keep a private key
  may declare `private_key_jwt` in that document and publish its public
  keys (`jwks_uri` or `jwks`); it then signs every token request with a
  short-lived JWT (RS256, PS256, ES256 or EdDSA), whose audience is
  LiteGen's issuer or token endpoint.
- **Redirect URIs** on HTTPS, or HTTP on `localhost`, `127.0.0.1` or `[::1]`,
  where any port matches.
- **PKCE with S256.**
- **`resource`** set to the endpoint URL (`https://litegen.example.com/mcp`
  or `https://litegen.example.com/admin/mcp`): one sign-in is for one
  endpoint. Ask for that endpoint's scopes: `ai:generate` and `ai:read`, or
  `admin:read` and `admin:write`.

Access tokens (`lgat_…`) last an hour. Refresh them with the refresh token
(`lgrt_…`), which every refresh replaces; keep the new one.

**The MCP SDKs** run the whole flow when LiteGen answers 401. In TypeScript,
give `StreamableHTTPClientTransport` an `authProvider`: an
`OAuthClientProvider` that keeps the client registration, the PKCE verifier
and the tokens. Its `redirectToAuthorization(url)` sends the person to
LiteGen; when your redirect URI receives the code, `transport.finishAuth(code)`
completes the sign-in, and the SDK refreshes tokens from then on.
[`scripts/mcp-smoke/oauth-e2e.mjs`](../../../scripts/mcp-smoke/oauth-e2e.mjs)
runs the flow against LiteGen, refresh and revocation included.

In Python, an `OAuthClientProvider` is the `auth` of the `httpx2.AsyncClient`
the transport uses. Its `redirect_handler` sends the person to LiteGen, and
its `callback_handler` returns what your redirect URI received (`code`,
`state` and `iss`, which the SDK checks):

```python
import asyncio
import webbrowser
from urllib.parse import parse_qs, urlsplit

import httpx2
from mcp import Client
from mcp.client.auth import OAuthClientProvider, TokenStorage
from mcp.client.streamable_http import streamable_http_client
from mcp.shared.auth import AuthorizationCodeResult, OAuthClientMetadata

URL = "https://litegen.example.com/mcp"


class Storage(TokenStorage):
    """Keep these in your app's database, per person, to skip signing in next time."""

    def __init__(self):
        self.tokens = self.client_info = None

    async def get_tokens(self):
        return self.tokens

    async def set_tokens(self, tokens):
        self.tokens = tokens

    async def get_client_info(self):
        return self.client_info

    async def set_client_info(self, client_info):
        self.client_info = client_info


async def send_to_litegen(authorization_url: str) -> None:
    webbrowser.open(authorization_url)


async def receive_code() -> AuthorizationCodeResult:
    # Your redirect URI's handler gets ?code=…&state=…&iss=…; here it is pasted in.
    query = parse_qs(urlsplit(input("Paste the URL LiteGen sent you to: ")).query)
    return AuthorizationCodeResult(code=query["code"][0], state=query["state"][0], iss=query["iss"][0])


async def main():
    auth = OAuthClientProvider(
        server_url=URL,
        client_metadata=OAuthClientMetadata(client_name="My app", redirect_uris=["http://127.0.0.1:3030/callback"]),
        storage=Storage(),
        redirect_handler=send_to_litegen,
        callback_handler=receive_code,
    )
    http = httpx2.AsyncClient(auth=auth, timeout=httpx2.Timeout(30, read=600))
    async with http, Client(streamable_http_client(URL, http_client=http)) as client:
        tools = await client.list_tools()
        print(len(tools.tools))


asyncio.run(main())
```

The SDK registers the app the first time, and refreshes the access token
when it expires.

**OpenAI's and Anthropic's APIs** take a token but neither sign in nor
refresh: get the token with an OAuth library (or the MCP SDKs' OAuth
client), pass it as `authorization` in the Responses API's `mcp` tool or as
`authorization_token` in Anthropic's MCP connector, and refresh it before
it expires.

## Checked against

On 2026-11-02:
<https://developers.openai.com/api/docs/guides/tools-connectors-mcp>,
<https://openai.github.io/openai-agents-python/mcp/>,
the OpenAI Agents JS guide (github.com/openai/openai-agents-js
`docs/src/content/docs/guides/mcp.mdx`),
<https://platform.claude.com/docs/en/agents-and-tools/mcp-connector>,
<https://code.claude.com/docs/en/agent-sdk/mcp>,
and the MCP SDKs' own source. The MCP TypeScript SDK (1.32.2) and Python
SDK (2.3.0) examples were run against a local LiteGen server: both listed
21 tools and 99 image models with an AI key. The OpenAI and Anthropic
examples were checked against docs only; their servers cannot reach a local
LiteGen. The OAuth section was checked on 2026-11-03 against a local
LiteGen: the TypeScript flow by `scripts/mcp-smoke/oauth-e2e.mjs` with SDK
1.32.2, and the Python example above with SDK 2.3.0, its two handlers
replaced by a script that approved the sign-in and returned the redirect.
It registered, signed in and listed 22 tools; in a second run, the SDK
refreshed an expired access token and the call went through.
