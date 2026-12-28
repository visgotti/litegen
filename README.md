# LiteGen

> One API for every image, video and 3D model. Like LiteLLM, but for media.

LiteGen is a gateway you run yourself. Your apps call one OpenAI-style API, and it sends each request to OpenAI,
Google, Black Forest Labs, Runway, Kling, fal, Replicate or whoever else has the model you name: over 600 models from
23 vendors. It adds what a team needs around them: keys, budgets, fallbacks from one vendor to the next, a log of
every request, stored results and a dashboard.

[Documentation](docs/README.md) · [Models](docs/providers.md) · [SDKs](sdks/README.md) ·
[MCP](docs/mcp/README.md) · [Changelog](CHANGELOG.md) · [litegen.ai](https://litegen.ai)

![The dashboard: a month of requests and what they cost, for an example studio](docs/img/dashboard.png)

## Start it

You need [Docker](https://docs.docker.com/get-started/get-docker/), with Compose 2.24.4 or later (`docker compose version`). In a terminal:

```bash
git clone https://github.com/visgotti/litegen.git && cd litegen
[ -e .env ] || (umask 077; sed -e "s|^LITEGEN__MASTER_KEY=.*|LITEGEN__MASTER_KEY=$(openssl rand -hex 32)|" \
  -e "s|^LITEGEN__SECRETS_KEY=.*|LITEGEN__SECRETS_KEY=$(openssl rand -base64 32)|" .env.example > .env)
docker compose up -d
```

The first start builds LiteGen, which takes a few minutes, or up to half an hour on a small server. Later ones take
seconds.

Open **http://localhost:4000** and sign up: the first account is the Owner's. Keep the file `.env` you have just made:
its `LITEGEN__SECRETS_KEY` is the only thing that can read the vendor keys you save.

**A first picture**, from a mock model that needs no vendor and costs nothing. In the dashboard's Playground, or:

```bash
export LITEGEN_API_KEY=$(sed -n 's/^LITEGEN__MASTER_KEY=//p' .env)
curl -sS http://localhost:4000/v1/images/generations \
  -H "Authorization: Bearer $LITEGEN_API_KEY" -H "Content-Type: application/json" \
  -d '{"model": "mock/visual-image-gen", "prompt": "a red fox in the snow"}' | cut -c 1-400
```

Open the `url` it prints.

**A real one.** Add a vendor's key under **Providers** in the dashboard, or put it into `.env` (`OPENAI_API_KEY=sk-…`) and
run `docker compose up -d` again. Then ask for one of its models, such as `openai/gpt-image-2.6-flare`.

**From your code.** Make a key for each app under **API keys**. OpenAI's own SDK makes and edits pictures here
([what is the same, and what isn't](docs/openai-sdk.md)):

```python
from openai import OpenAI

client = OpenAI(base_url="http://localhost:4000/v1", api_key="sk_live_…")
image = client.images.generate(model="openai/gpt-image-2.6-flare", prompt="a red fox in the snow")
```

For video and 3D there are [SDKs for TypeScript and Python](sdks/README.md), or [plain HTTP](docs/api.md).

## Run it for your team

1. **HTTPS.** On a server with a domain, put two lines into `.env` and run `docker compose up -d`:

   ```bash
   LITEGEN_DOMAIN=litegen.example.com
   COMPOSE_FILE=docker-compose.yml:docker-compose.https.yml
   ```

   The certificate comes by itself. Without HTTPS a browser on another computer doesn't stay signed in
   ([the exception](docs/configuration.md#signing-in-over-plain-http), for a network you trust).
2. **Before others can reach it:** make your account, or name the only address that may (`LITEGEN__OWNER_EMAIL`). Copy `.env`
   somewhere safe, and have [a backup](docs/deploying.md#backups) made every night.
3. **Invite people** under **Members**. LiteGen sends no email: you get a link, and hand it over.
4. **A new version:** save the database, then `git pull && docker compose up -d --build`
   ([more](docs/upgrading.md)).

[Other ways to run it](docs/deploying.md): one container with SQLite, from source, a DigitalOcean server set up by script,
several servers.

## What it does

- **One API** for pictures, video and 3D, strict about what each model takes, with a price for every request before you make
  it ([the API](docs/api.md)).
- **Routes:** another vendor when one fails, a share for each, the cheapest or the fastest first
  ([model routes](docs/gateway-settings.md#model-routes)). And several keys for one vendor: one that is refused, unpaid or busy
  fails no request that another can serve ([keys](docs/provider-config.md#api_key-api_keys)).
- **Budgets and limits** for each key, app, person and customer, and who spent what
  ([keys and budgets](docs/management-api.md)).
- **Results kept** on the server's disk, for 7 days unless you set another time, or in your bucket, behind public, signed or
  private links ([stored files](docs/storage-access.md)).
- **3D models** in the file format you ask for, whatever the vendor sent, and a converter ([3D](docs/3d.md)).
- **For AI agents:** an MCP server for Claude Code, ChatGPT, Cursor and others ([MCP](docs/mcp/README.md)).
- **Your own code** around every call, in Python, Node or Bun ([hooks](docs/hooks.md)).
- **A log of every request**, metrics for Prometheus and traces for OpenTelemetry ([monitoring](docs/monitoring.md)).
- **Alerts** to Slack, Discord or an address of yours: a budget that is reached, a vendor that refuses your key, has no credit for it
  or keeps failing ([alerts](docs/management-api.md#alerts)).

## Vendors

<!-- vendors -->

| Vendor | Makes | Its key | Models |
| --- | --- | --- | --- |
| [OpenAI](docs/providers.md#openai) | pictures | `OPENAI_API_KEY` | 5 |
| [Google](docs/providers.md#google) | pictures | `GOOGLE_API_KEY` | 7 |
| [Black Forest Labs](docs/providers.md#black-forest-labs) | pictures, video | `BFL_API_KEY` | 18 |
| [Ideogram](docs/providers.md#ideogram) | pictures, video | `IDEOGRAM_API_KEY` | 29 |
| [Recraft](docs/providers.md#recraft) | pictures | `RECRAFT_API_TOKEN` | 33 |
| [Leonardo.Ai](docs/providers.md#leonardoai) | pictures, video | `LEONARDO_API_KEY` | 5 |
| [Runway](docs/providers.md#runway) | pictures, video, 3D | `RUNWAY_API_KEY` | 67 |
| [Luma](docs/providers.md#luma) | pictures, video | `LUMA_API_KEY` | 5 |
| [Kling](docs/providers.md#kling) | pictures, video | `KLING_API_KEY` | 14 |
| [MiniMax](docs/providers.md#minimax) | pictures, video | `MINIMAX_API_KEY` | 20 |
| [ByteDance](docs/providers.md#bytedance) | pictures, video | `ARK_API_KEY` or `BYTEDANCE_API_KEY` | 15 |
| [xAI](docs/providers.md#xai) | pictures, video | `XAI_API_KEY` or `GROK_API_KEY` | 7 |
| [Alibaba Cloud](docs/providers.md#alibaba-cloud) | pictures, video | `DASHSCOPE_API_KEY` | 24 |
| [Amazon Bedrock](docs/providers.md#amazon-bedrock) | pictures, video | `BEDROCK_ACCESS_KEY_ID` and `BEDROCK_SECRET_ACCESS_KEY` | 4 |
| [Tencent Hunyuan](docs/providers.md#tencent-hunyuan) | video | `TENCENT_SECRET_ID` and `TENCENT_SECRET_KEY` | 2 |
| [Tencent TokenHub](docs/providers.md#tencent-tokenhub) | pictures, video, 3D | `TOKENHUB_API_KEY` | 47 |
| [Vidu](docs/providers.md#vidu) | pictures, video | `VIDU_API_KEY` | 15 |
| [PixVerse](docs/providers.md#pixverse) | video | `PIXVERSE_API_KEY` | 10 |
| [Tripo](docs/providers.md#tripo) | pictures, 3D | `TRIPO_API_KEY` | 9 |
| [Meshy](docs/providers.md#meshy) | 3D | `MESHY_API_KEY` | 12 |
| [PixelLab](docs/providers.md#pixellab) | pictures | `PIXELLAB_API_KEY` | 6 |
| [Replicate](docs/providers.md#replicate) | pictures, video | `REPLICATE_API_TOKEN` | 20 |
| [Fal](docs/providers.md#fal) | pictures, video, 3D | `FAL_KEY` | 257 |

<!-- /vendors -->

[Every model, its price, and what is missing](docs/providers.md).

## Help, and helping

[The documentation](docs/README.md) goes by what you want to do. When something is wrong:
[the runbook](docs/RUNBOOK.md), by what you see, and [every error code](docs/errors.md).

To change LiteGen: [CONTRIBUTING.md](CONTRIBUTING.md).

### Environment variable reference

Moved to [docs/configuration.md](docs/configuration.md#every-variable).

### OAuth setup

Moved to [docs/accounts.md](docs/accounts.md#signing-in-with-github-or-google).

## License

MIT
