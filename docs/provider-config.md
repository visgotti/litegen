# Provider config: keys, hosts, headers, model names

Every vendor litegen calls is configured the same way, in `litegen.yaml`
(`providers.<name>`), in `LITEGEN__PROVIDERS__<NAME>__<FIELD>` environment
variables, or at runtime through `PUT` or `PATCH /v1/admin/providers/{name}`
([management-api.md](management-api.md)). A field set at runtime wins over
the file; a field left unset falls back to it. In-flight jobs keep the
config they started with.

At startup, for each field: a `LITEGEN__PROVIDERS__<NAME>__<FIELD>` variable
beats the vendor's own variable (`OPENAI_API_KEY`, `FAL_KEY`, …), which beats
the file. A blank vendor variable counts as unset, so compose's
`${OPENAI_API_KEY:-}` never blanks a key set elsewhere, and a startup warning
names a variable or file value that another one hides. In the file, a key can
also come from a variable by name, LiteLLM's way: `api_key: os.environ/OPENAI_API_KEY`.
The whole order is in [configuration.md](configuration.md#which-source-wins).

```yaml
providers:
  openai:
    api_key: sk-...                  # or api_keys: "sk-a:3,sk-b:1" (weighted)
    api_base: https://gateway.example/openai/v1
    extra_headers:
      cf-aig-authorization: Bearer cf-token
      OpenAI-Organization: org-123
    model_mapping:
      openai/gpt-image-2.6-flare: my-gpt-image-deployment
  fal:
    api_key: ...
    api_base: https://gateway.example/fal
    options:
      platform_api_base: https://gateway.example/fal-platform
```

These fields apply to every vendor (a test drives every adapter against a
mock vendor to hold them to it: `proxy/config_conformance.rs`).

## `api_key`, `api_keys`

One key, or a weighted pool (`"key:weight,key"`). A pool takes turns by job:
each new job goes out on the next key, as many in a row as that key's weight,
and stays on it to the end. Its uploads, its submit, every poll and its cancel
use that one key, so the keys of a pool may belong to different accounts. A
3D operation on a generation the same vendor account made runs on that
generation's key.

**A key that can't be used fails no request that another key of the pool can
serve.** A submit that the vendor turns down for its key goes out on the next
one at once, and the key it came on is left alone for a while:

| What the vendor says of the key | For how long |
|---|---|
| It was sent all it takes for now. | As long as the vendor asks (`Retry-After`), an hour at most, or else 30 seconds. |
| It is wrong, revoked or blocked, or its account can't pay. | 5 minutes. |
| Its account may not use this model. | 5 minutes, for this model. |

- litegen goes by each vendor's own codes, because the status doesn't always
  tell: an account without credit gets a 429 at OpenAI, and a wrong key a 400 at
  Google. A request that the vendor refuses for what it asks is never tried on
  another key.
- With every key in trouble, a request asks each of them once. If one is only
  busy, litegen then waits for it as it does for a vendor that is busy
  ([gateway-settings.md](gateway-settings.md#retries)).
- An organization's own pool works the same way. What it is told of a key that a
  vendor turned down says which one that was: `The request ran on the key saved under
  Providers (…a1b2)`.
- With Redis, the replicas tell one another which keys are left alone
  ([scaling.md](scaling.md)).

The row of a video, a 3D model or a late image records which key took it, the
only one too, by a salted fingerprint, never the key. A restart and the
other replicas read it there, and no answer has it. If you take a key out of the pool while its jobs
run, litegen asks about them on the keys that are left, which finds a job only
if one of them is of the same account. So leave an account's key in the pool
until its jobs have finished. A job isn't failed because its vendor stops taking
the key it runs on: litegen goes on asking, for as long as a job may take, and
has the result once you replace the key or pay the account.

Signing vendors (Bedrock, Hunyuan) take `key_id` and `key_secret` instead, and
Hunyuan a `region`. Kling takes an API key since 2026-11-03 (its access/secret
key pair works only on its legacy API design). An organization's own key (BYO, set on the dashboard's
Providers page) replaces these per request; everything else on this page
still comes from the operator's config, whether or not the gateway has a key
of its own for the provider. So to send every organization's calls through
your proxy, set `api_base` and leave the key out. A key saved through the admin API
stays until a `PATCH` sends it as `""` (the file's key applies again) or the
runtime config is deleted; a `PUT` or `PATCH` that leaves it out keeps it.
`api_key` and `api_keys` count as one setting: either one set at runtime
replaces both of the file's or the environment's, and either one saved replaces
the other one stored before. Sent together, both are kept, and the pool is the
one that serves.

To copy keys from a file into the database without handling them, see
[Importing keys from a file](#importing-keys-from-a-file).

A replica that can't open a stored config takes the provider out of service
and logs which one: it was encrypted with another `LITEGEN__SECRETS_KEY`, or
a newer version wrote it. The config may say another host or that the provider
is off, so the vendor isn't called on the file's settings instead. One that is
running keeps what it has. Give the replica the right key, or delete the
stored config (`DELETE /v1/admin/providers/{name}`).

## What a model needs beside the key

A few models need more than their vendor's key: Luma Ray 2 on Bedrock a bucket
to write its videos to, Alibaba's HappyWan the key's workspace. The catalog says
so on the model (`needs_setting`), with the name `GET /v1/providers` lists the
setting under:

| Models | `needs_setting` | The gateway's own | An organization's, in the `credentials` it stores |
|---|---|---|---|
| `bedrock/luma.ray-v2:0` | `s3_output_uri` | `credentials_extra: { s3_output_uri: … }`, or the option of that name | `s3_output_uri` |
| `alibaba/happywan`, `alibaba/happywan-prime` and their edit and extend models | `workspace_id` | `credentials_extra: { workspace_id: … }`, or `DASHSCOPE_WORKSPACE` | `workspace_id` |

The bucket is in us-west-2, where Bedrock runs Ray 2, and of the key's own
account.

Where the key that would be used has no such setting, the model is listed with
`is_available: false`, MCP's `list_models` leaves it out, and a quote or a
generation answers 400 `provider_not_configured`, naming the setting and where
to put it. An organization's own key never borrows the gateway's setting. A
model route passes such a deployment over and uses the next one. Behind an
`api_base` of the operator's no workspace is asked for.

One that can't work, such as a region the vendor doesn't have or a bucket's
address that isn't `s3://bucket/prefix`, serves nobody either: litegen says so
as of one that is missing. And it is refused when it is saved, in words
that say what is taken: 400 `credentials_incomplete` for an organization's, 400
`invalid_provider_config` for the gateway's own. An import leaves that provider
out and says why.

## `enabled`

`enabled: false` takes the provider out of service for everyone: the
gateway's own key, and an organization's own key too. Its models are listed
with `is_available: false`; a quote or a generation answers 400
`provider_not_configured`, saying that the gateway's operator turned it off;
and a model route skips its deployments there. A job the vendor already has
is still polled, delivered and cancelled. The provider's other settings stay
stored, and apply again when it is turned back on.

A provider whose stored settings can't be read is out of service too, since
nobody can tell what they say: the refusal says that, and the server's log says
why. The usual reason is another `LITEGEN__SECRETS_KEY` than the one it was
saved with.

Without `enabled: false`, a provider the gateway has no key for still serves
an organization that brings its own.

## `api_base`

Where litegen sends the vendor's API calls: the vendor's own host by
default, or a proxy or AI gateway (Cloudflare AI Gateway, Helicone, a
corporate egress proxy). Write it with its `https://` (or `http://`): one
without stops the start, and a save with it is refused. Every API call goes
there: submits, polls, cancels and health checks. The key is never sent to a
host the operator didn't configure:

- **fal** takes one `api_base` for its queue (video, 3D, FLUX 3 and 3.1 Image
  and the image models of other vendors it resells) and its sync host (its
  quick image models: the other FLUX models, SDXL, Recraft, Bria, background
  removal and SAM). fal's own queue host means fal's sync host for the quick
  ones, fal's own sync host means its queue host for the queued ones, and any
  other base is used for both.
  A key is checked on fal's Platform API,
  which a proxy may not serve. Through a proxy, the check asks the proxy's
  queue instead, never `api.fal.ai`, unless `options.platform_api_base` says
  where the Platform API is ([Checking a key](#checking-a-key)).
  `options.sync_api_base` names the sync host outright.
- **BFL** answers each job with a `polling_url` on the regional host that
  holds the task. litegen follows it when it is on `api_base`'s origin or an
  https `*.bfl.ai` host, and refuses any other (a video job is then asked for
  by its id on `api_base`).

A redirect is followed only within the same origin, since the key and
`extra_headers` go along. One to another host fails the call: set `api_base`
to the host it names.

Result files (images, videos, meshes) are downloaded from wherever the
vendor stores them, without the key.

The user info of an `api_base` (`https://user:pass@proxy.example/v1`, a
proxy's basic auth) is a credential. litegen calls the whole URL, but the
provider view (`GET /v1/admin/providers`) and the audit log show
`https://[redacted]@proxy.example/v1`. A `PUT` or `PATCH` that sends that
value back unchanged keeps the URL in force. To change the URL, send it whole, user info included: any other
URL with `[redacted]` for its user info is refused (400
`invalid_provider_config`). A URL in `options` is shown, kept and refused
the same way. The user info is stored in plain text unless
`encrypt_provider_credentials` is on ([Credentials at rest](#credentials-at-rest)).

### Alibaba: the key's region and workspace

An Alibaba Cloud Model Studio key works in one region only, and each region has
[hosts](https://www.alibabacloud.com/help/en/model-studio/base-url), models and
prices of its own. litegen takes a key for Singapore's (`ap-southeast-1`) unless
a region is named beside it:

| Beside the key | The gateway's own | An organization's, in the `credentials` it stores |
|---|---|---|
| Region | `region`, or `DASHSCOPE_REGION` | `region` |
| Workspace (`llm-…`) | `credentials_extra: { workspace_id: … }`, or `DASHSCOPE_WORKSPACE` | `workspace_id` |

The admin API (`PUT` or `PATCH /v1/admin/providers/alibaba`) takes `region` and `credentials_extra` too, and
an [import](#importing-keys-from-a-file) reads both variables beside the key.

Where litegen then calls, the first that applies:

1. `api_base`, when it is set, whatever the region and workspace say.
2. `https://{workspace}.{region}.maas.aliyuncs.com/api/v1`, for a named
   workspace. Alibaba recommends it for production, HappyWan runs nowhere else,
   and it takes larger requests: Qwen-Image's input images travel in the
   request, which may be 128 MiB there and 16 MiB on a shared host.
3. The host a region's workspaces share, which any key of the region works on.
   Singapore, Beijing (`cn-beijing`), Hong Kong (`cn-hongkong`) and Virginia
   (`us-east-1`) have one. Frankfurt (`eu-central-1`) and Tokyo
   (`ap-northeast-1`) don't, so a key there needs its workspace.

An organization names its region and workspace on the dashboard's Providers
page, under its keys, or through the API (`POST
/v1/orgs/{org_id}/provider-credentials`). Storing the keys again replaces those
too, so send them along; a `GET` on the same path shows them as `settings`. The
gateway's own workspace never applies to an organization's key.

Outside Singapore, know that:

- litegen quotes and bills the catalog's prices, which are Singapore's
  (International). On 2026-12-23 no region charged more for a model litegen
  carries, and most charged 4 to 18% less, as did a Singapore workspace of the
  Global scope
  ([prices](https://www.alibabacloud.com/help/en/model-studio/model-pricing)).
- A region may not have a model. PixVerse's and Vidu's run in Singapore only,
  after you switch each on in the Model Studio console. A Virginia workspace of
  the United States scope knows HappyWan Prime as `happywan-prime-us`
  ([`model_mapping`](#model_mapping)).

## `extra_headers`

Headers added to every request litegen sends to the vendor's API: a gateway's
own auth (`cf-aig-authorization`, `Helicone-Auth`), an
`OpenAI-Organization` or `OpenAI-Project`, a tracing or tenant header.

- A header litegen sets itself on a request (the vendor's auth,
  `Content-Type`) wins over an extra header of the same name: extra headers
  add, and never replace the vendor's auth.
- They never go to result downloads or to a vendor's presigned upload URL
  (object stores and CDNs aren't the vendor's API).
- On signing vendors (Bedrock's SigV4, Tencent's TC3) they go out unsigned,
  which both schemes allow.
- litegen refuses, at startup and from the admin API, a header that isn't
  valid HTTP and the framing and hop-by-hop headers a default would break:
  `Host`, `Content-Length`, `Transfer-Encoding`, `Connection`, `Keep-Alive`,
  `Upgrade`, `TE`, `Trailer`, `Proxy-Authorization`, `Proxy-Connection`. So is
  one header written twice (`Helicone-Auth` and `helicone-auth`). The error
  names the provider and the header.
- The admin API never shows their values. The provider view lists their
  names (`extra_header_names`). Sent back in a `PUT`, those names keep the
  values they have; a header named neither there nor in `extra_headers` goes.
  The audit log keeps the names, never the
  values: a change's `provider.configure` entry shows `[redacted]` for each
  one. Entries written before 2026-11-14 kept the values. Migration 027
  redacts them, and [the upgrade notes](upgrading.md#provider-header-tokens-in-old-audit-entries)
  say which tokens to rotate.
- A value set through the admin API is stored in plain text in
  `provider_configs.settings_json` while the gateway setting
  `encrypt_provider_credentials` is off, the default, and encrypted with the
  provider's keys once it is on ([Credentials at rest](#credentials-at-rest)).
  Headers set in `litegen.yaml` or in variables aren't stored in the
  database.
- A `PUT` replaces the settings whole: `extra_headers` replaces the stored
  map, and a `PUT` without it drops the runtime headers (the file's apply
  again). Only the keys, left out, and the headers that `extra_header_names`
  names keep their value. One of the file's that is named beside
  `extra_headers` is stored with those.
- A `PATCH` changes only the fields it sends, so a save of a few fields, as
  the dashboard's Configure form makes, keeps the headers. `extra_headers`
  sent replaces the stored map whole, `null` drops it (the file's apply
  again), and a `PATCH` without it keeps it. A key left out or `null` keeps
  its stored value; one sent as `""` removes it, and the file's key applies
  again.

## `model_mapping`

Sends a catalog model to the vendor under another name: a vendor's newer
version before litegen's catalog carries it, an Azure-style deployment
name, a fine-tune, a private fal app.

- Keys are catalog ids (`bfl/flux-pro-1.1`) or ids without the provider
  prefix (`flux-pro-1.1`); the full id wins when both are set.
- Only the name the vendor sees changes: the body field or URL path segment
  that names the model. The catalog row still decides the params litegen
  accepts, the price it bills and the endpoint it calls. On fal, where the
  endpoint path is the model, the mapping replaces the path in whichever
  mode the request's references chose; map a row with a text and an image
  endpoint only to an app that serves both.
- Replicate takes `owner/name` for an official model or `owner/name:version`
  (AnimateDiff also a bare version hash). The request keeps the row's own
  input names.
- Some vendors take no model id at all: litegen picks the endpoint or action
  per row. A mapping for them does nothing: Ideogram (endpoint and
  `rendering_speed`), PixelLab (one endpoint per model), Hunyuan (Tencent's
  `X-TC-Action`), most of Recraft's image tools (background removal,
  erasing, vectorizing, upscales, details, remix), Meshy's rig and
  animations, and Tripo's animations and views.
- Tripo's rig picks its model by the skeleton: one for humanoids, another
  for creatures. A mapping of `tripo/rig` replaces both.
- At startup litegen logs a warning for each mapping key that names no model
  of its provider (a typo, a retired id) or that can't be used.

## `options`

Vendor-specific settings, read only by the adapter they belong to:

| Provider | Option | What it does |
|---|---|---|
| fal | `sync_api_base` | The host fal's quick image models run on (default: fal's sync host, or `api_base` when that is a proxy). FLUX 3 and 3.1 Image and the models it resells are queued on `api_base`, as video and 3D are. |
| fal | `platform_api_base` | fal's Platform API, which a [key check](#checking-a-key) asks (default: fal's own; behind a proxy `api_base`, the proxy's queue is asked instead). |
| bedrock (video) | `s3_output_uri` | The S3 prefix Luma Ray 2 writes its videos to: [required for them](#what-a-model-needs-beside-the-key). An organization's own key needs a bucket of its own account: `s3_output_uri` beside the key, in the `credentials` it stores, or under its keys on the dashboard's Providers page. |
| bedrock (video) | `s3_api_base` | The S3 host litegen reads the finished videos from (default: the bucket's own AWS host): an S3-compatible proxy. |

The provider view and the audit log show each URL in `options` with
`[redacted]` for its user info, as for `api_base`, and a save that sends it
back as shown keeps the URL in force.

## Credentials at rest

A runtime provider config (one saved through the admin API or the
dashboard) is stored in `provider_configs`. Its keys (`api_key`,
`api_keys`, `key_id`, `key_secret`) are always encrypted with
`LITEGEN__SECRETS_KEY` (AES-256-GCM); without the key, a key can't be saved.
Its other credentials, each `extra_headers` value and the user info of
`api_base` and of the URLs in `options`, follow the gateway setting
`encrypt_provider_credentials` (`PUT /v1/admin/settings`):

- **Off**, the default: they are stored in plain text in `settings_json`,
  and the row is exactly what versions before 2026-11-15 write and read.
- **On** (it needs `LITEGEN__SECRETS_KEY`, else the save is a 400
  `secrets_key_missing`): they are encrypted with the keys, and
  `settings_json` keeps `[redacted]` in their place. A header's name stays
  readable. A version before 2026-11-15 can't read such a row: it would send
  `[redacted]` to the vendor or gateway.

Each save of the gateway settings stores every runtime provider config again
as the setting says, on the replica that takes the save. Turning it on
encrypts what was stored in plain text. Turning it off (a save that sets it
to `false` or `null`) stores each row again as older versions read it.
Unlike the other gateway settings, a save that leaves it out keeps it as
stored, so a client written before it existed can't turn it off. A
row keeps its `updated_at`. When the setting switches, or a row is stored
again, the save logs one line and writes one audit entry,
`provider.encrypt_credentials` or `provider.decrypt_credentials`, with the
number of configs stored again and their names. A save reads the setting
again after its pass, and passes again if another save switched it
meanwhile. A provider save on another replica reads the setting again after
its own write. So a save that races the switch still ends as the setting
that stands says.

A start never stores a row again; it follows the stored setting, and says
what to do, never naming a value:

- With the key set and the setting off: a notice to turn it on once every
  replica runs this version (a single replica can turn it on at once), as
  a warning that names the configs keeping credentials in plain text, if any.
- Configs that keep encrypted credentials while the setting is off: a
  warning naming them, since an older version can't read them. A save of the
  gateway settings stores them as older versions read them.
- Configs that keep credentials in plain text while the setting is on (saved
  by an older version, or by a replica without the key): a warning naming
  them. A save of the gateway settings encrypts them.
- Without the key: a warning naming the configs that keep credentials in
  plain text, and one more if the setting is on, since that replica can't
  read encrypted credentials.

Turning it on, and back off before a rollback, are steps in the runbook
([RUNBOOK.md](RUNBOOK.md#provider-credentials-at-rest)).

## Checking a key

A wrong key is stored like a right one, and shows only once a generation fails.
So ask, after storing one:

| Whose key | Ask with | Who may |
|---|---|---|
| an organization's own | `POST /v1/orgs/{org_id}/provider-credentials/{provider}/check`, 10 times a minute | its Owner and Admins, and the master key |
| the gateway's, from the environment and `litegen.yaml` too | `POST /v1/admin/providers/{name}/check` | the gateway's admin |

```json
{ "vendor": { "verdict": "refused", "no_credit": false, "message": "OpenAI refused the key (HTTP 401): Incorrect API key provided" } }
```

Of several keys each is asked about (an organization's first 20), and the answer
is the worst of them. Nothing changes, whatever it says. The gateway's key can be
asked about while its provider is switched off. The MCP tools are
`check_org_provider_credential` and `check_gateway_provider`. `GET /health`, and
an [import of keys](#importing-keys-from-a-file), ask the same.

Each check shows a key to its vendor with one request that costs nothing and
starts nothing. The answer is one of three:

- **accepted**: the vendor knows the key. A key whose account has no credit
  left is a good key: `no_credit` says so beside it, and nothing is made on it
  until the account is paid. So is a key that may not do the one thing the check
  asks, and the message says that.
- **refused**: the vendor says the key is wrong, revoked or not allowed (from
  this server's address, say). The message has its own words.
- **unknown**: nothing was learned. No connection, no answer within 10
  seconds, a `5xx`, a `429`, a web page or a firewall's block where the API's
  answer should be, or an answer the vendor's docs don't explain.

`GET /health` asks each vendor once about each key, for all the modalities it
serves. A provider is `healthy` when a key of the gateway's there was accepted and
its account can pay. With several `api_keys` one such key is enough, since it
serves what the others can't; `keys` has what the vendor said of each, by its label
or its last four characters, and whether litegen leaves it alone for now
([above](#api_key-api_keys)).

A single-tenant gateway runs on one organization, and what that saves under Providers on
the dashboard stands in front of the gateway's own key: its requests go out on it. So
the report asks about that key too, in an entry of its own, whose `whose` is
`organization` (`gateway` for the others) and whose `message` begins with `Saved
under Providers`. No other organization's keys are in it, and none at all on a hosted
gateway.

Many a vendor takes a key that it is only asked about, whatever its account can
pay (the table below). So what it said to a request counts too, for five minutes
or until the next request on that key is served: that it refuses the key, or that
the account has no credit. `message` says where that is known from.

A vendor can take the key and make nothing all the same. So the report has two
things more, which no check asks a vendor for:

- `circuits`: the models that kept failing and that litegen sends nothing to for a
  while ([gateway-settings.md](gateway-settings.md#the-vendor-timeout-and-the-circuit-breaker)),
  with the seconds left. An entry whose `model` is null is the gateway's own key
  there, for every model.
- `recent`, per provider and modality: how many requests there were in the last 15
  minutes, and how many of them failed, for whatever reason.

It is `503` and `degraded` while a provider isn't healthy or a circuit is open.

The request goes where the provider's generations go, with the same `api_base`,
`extra_headers` and signing. So a proxy has to let the request below through,
and a refusal can be the proxy's own.

No check says whether a key may use a given model. What else each one can't
tell:

| Provider | What the check asks for | What it can't tell |
|---|---|---|
| alibaba | One model its region serves: `GET /models?page_no=1&page_size=1` | The balance, unless it is overdue. Another region's key is refused as a wrong one is |
| bedrock | One asynchronous job: `GET /async-invoke?maxResults=1`, in us-west-2, where its models run | Whether the credential may run a model. One without `bedrock:ListAsyncInvokes` is accepted, with a note |
| bfl | The credits: `GET /v1/credits` | |
| bytedance | One video task: `GET /contents/generations/tasks?page_num=1&page_size=1` | The balance, unless it is overdue |
| fal | The price of one endpoint, on fal's Platform API: `GET /v1/models/pricing`. Through a proxy with no `platform_api_base`, a request that can't exist, on the queue: `GET /fal-ai/trellis/requests/00000000-0000-0000-0000-000000000000/status` | The balance, unless fal has locked the account over it |
| google | One model: `GET /v1beta/models?pageSize=1` | The balance, unless prepaid credit has run out. A key made in the last minute can be refused: Google takes up to a minute to turn it on |
| hunyuan | A video job that can't exist: `DescribeHunyuanToVideoJob`, for job `0` | Whether the account has bought the service. A credential without `vclm:DescribeHunyuanToVideoJob` is accepted, with a note |
| ideogram | The custom models it owns: `GET /models?scope=owned` | The balance |
| kling | The last day's resource packages: `GET /account/costs` | A pay-as-you-go balance, unless it is in arrears. Kling takes one such request a second, so a second one right after can be unknown |
| leonardo | Whose key it is: `GET /me` | The balance |
| luma | The credits: `GET /credits` | |
| meshy | The balance: `GET /openapi/v2/balance` | A credit limit set on the key, and whether the plan may create tasks (the Free plan mostly may not). A key without `account:balance:read` is accepted, with a note |
| minimax | One video task: `GET /v2/query/video_generation?page_num=1&page_size=1` | The balance, which takes a MiniMax Admin Key |
| openai | The models it may use: `GET /v1/models` | The balance and any spend limit. A restricted key without `api.model.read` is accepted, with a note |
| pixellab | The balance: `GET /balance` | |
| pixverse | The balance: `GET /openapi/v2/account/balance` | |
| recraft | Whose key it is, with the balance: `GET /v1/users/me` | |
| replicate | Whose token it is: `GET /v1/account` | The balance |
| runway | The organization, with its balance: `GET /v1/organization` | |
| tokenhub | The models it serves: `GET /v1/models` | The balance, unless it is in arrears, and a limit set on the key |
| tripo | The balance: `GET /v3/account/balance` | |
| vidu | The credits: `GET /ent/v2/credits` | |
| xai | What the key may do: `GET /v1/api-key` | The balance, which takes a Management API key |

## Importing keys from a file

`POST /v1/admin/providers/import-keys`, or the MCP tool `import_provider_keys`
on `/admin/mcp`, copies provider keys from a file on litegen's server into the
database. Whoever asks never sees a key: litegen reads the file itself,
encrypts what it finds, and answers with names and last-four-character hints.
An agent can set a gateway up this way with no key in its context, its
transcript or its model provider's logs, which passing a key to
`set_gateway_provider` can't avoid.

**Set it up once**, in `litegen.yaml` or the environment, and restart:

```yaml
secrets_key: "…"                 # `openssl rand -base64 32`; better in LITEGEN__SECRETS_KEY
provider_key_files:              # nothing can be imported unless listed here
  - ~/keys/litegen.env           # a file
  - /run/secrets                 # or a directory, for every file under it
```

As a variable: `LITEGEN__PROVIDER_KEY_FILES=~/keys/litegen.env,/run/secrets`.
A leading `~/` is the home directory of the user litegen runs as. In a
container, mount the file, and list the path it has inside.

**Then import**, as the gateway's admin (the master key; in single-tenant mode
also an owner, an admin or an `admin`-scope key). On the dashboard: Gateway,
Providers, **Import keys from a file**, which shows what an import would do
before it does it. Or through the API:

```bash
curl -X POST http://localhost:4000/v1/admin/providers/import-keys \
  -H "Authorization: Bearer $LITEGEN_API_KEY" -H "Content-Type: application/json" \
  -d '{ "dry_run": true }'
```

```json
{
  "file": "/home/me/keys/litegen.env", "dry_run": true,
  "data": [
    { "provider": "fal", "status": "imported", "variables": ["FAL_KEY"], "key_hint": "…9c1e", "detail": null,
      "vendor": { "verdict": "accepted", "no_credit": false, "message": "fal accepted the key" } },
    { "provider": "openai", "status": "kept", "variables": ["OPENAI_API_KEY"], "key_hint": "…a1b2",
      "detail": "another key (…77f0) is stored: overwrite: true replaces it",
      "vendor": { "verdict": "refused", "no_credit": false, "message": "OpenAI refused the key (HTTP 401): Incorrect API key provided" } }
  ],
  "unmatched": ["MY_RUNWAY_THING"], "other_variables": 4, "unreadable_lines": 0, "warnings": []
}
```

| Field | What it does |
|---|---|
| `file` | Which listed file, or file in a listed directory. Leave it out when only one file is listed. |
| `dry_run` | Says what an import would do and stores nothing. |
| `providers` | Imports only these. |
| `variables` | Says whose key a variable holds when its name doesn't: `{ "MY_RUNWAY_THING": "runway" }`, or `"bedrock.key_id"` and `"bedrock.key_secret"` for a key pair. |
| `overwrite` | Replaces a different key that is already stored. Without it the stored key is kept. |
| `check` | On unless `false`: shows each key to its vendor first, with a request that costs nothing, on a dry run too. |

**A key its vendor refuses is not stored** (`status: refused`), so a mistyped
key never replaces one that works. `vendor` has the verdict and the vendor's own
words. Every key of a pool is asked about, and one refused key refuses the pool.
A vendor that can't be asked (`verdict: unknown`: no connection, or it is down)
stops nothing. A key for another region is refused like a wrong one: set the
region or `api_base` beside it, or import with `check: false`.

**What the file may be:**

- a `.env` file, which is what any name but these is read as, by the rules of
  litegen's own ([`.env`](configuration.md#env)). A `$NAME` in it stands for
  another line of the file, never for a variable litegen runs with. A line that
  can't be read is counted (`unreadable_lines`) and named in `warnings`, and
  what it sets isn't imported;
- a file of variables in a format litegen reads its own config file in:
  `.yaml`, `.yml`, `.json`, `.json5`, `.toml`, `.ini` or `.ron`;
- litegen's own config file (`litegen.yaml`), whose `providers` section moves
  into the database.

Variables go by the names litegen starts from (the
[vendor keys](configuration.md#vendor-keys) and
`LITEGEN__PROVIDERS__…`), and by those the vendors' SDKs and LiteLLM read where
they differ (`GEMINI_API_KEY`, `RUNWAYML_API_SECRET`, `LUMAAI_API_KEY`, …). A
provider's region and `api_base` come with its key when the file sets them,
and so does Alibaba's workspace (`DASHSCOPE_WORKSPACE`).
`AWS_ACCESS_KEY_ID` is never taken for Bedrock's unasked, since that name holds
any AWS credential: map it.

**What keeps it safe:**

- Only listed files are read, after symlinks and `..` are resolved. Any other
  path, a missing one included, gets the same 403, so the API can't be used to
  look around the server's disk.
- The keys are stored encrypted with `LITEGEN__SECRETS_KEY`
  ([Credentials at rest](#credentials-at-rest)). Without it nothing is
  imported. Keep a copy of that key somewhere other than the database and its
  backups: losing it means importing again.
- No answer, log line or audit entry holds a key or a line of the file. The
  audit log records who imported which file for which providers
  (`provider.import_keys`).
- Variables that belong to no provider are counted, not named, and litegen's
  own settings (its master key, say) can't be mapped to one, whichever name and
  kind of file they stand in: `LITEGEN__MASTER_KEY` in a `.env` file, or
  `master_key` in a config file.
- A file other users of the server can read gets a warning. Once its keys are
  imported, you can delete it.

**What it doesn't stop.** Whoever may import may also configure providers. They
can map any other variable in a listed file to one, so list files that hold
provider keys and nothing else. And they can change a provider's `api_base`,
after which litegen sends its stored key to that host. Give an agent that only
generates an AI key, which can do neither ([permissions](mcp/permissions.md)).

## What litegen does with a vendor's answers

These hold for every vendor:

- A rate limit (`429`) is retried after the wait the vendor names
  (`Retry-After`), with backoff and jitter
  ([gateway-settings.md](gateway-settings.md)).
- A gateway's `5xx` page, a `408` or a `429` on a submit is retried; on a
  poll it is asked again. A job the vendor accepted is never submitted twice.
- A job state the vendor doesn't document fails the generation at once,
  naming the state, rather than polling until the job's maximum age.
- A request's `extra` passes vendor knobs through, never over a field
  litegen sets (the model, the prompt, the size, the references). It never
  sets where a result goes or who can see it either: a vendor's callback or
  webhook URL, a storage destination or a publish switch (`isPublic`,
  `public`). litegen polls every job and fires your key's webhook, handing
  files out in your app's access mode ([storage-access.md](storage-access.md)).
- A key the model types in `extra_params` (`GET /v1/models/{id}`) is checked
  like a param, in either mode: a wrong value is 400 with
  `param: "extra.<key>"` before any vendor call.
- A number param whose catalog row lists `values` takes only those
  (400 `param_enum_mismatch`), and the dashboard offers them as a list.

## Upgrading a custom model folder or runtime model

A deployment with its own `LITEGEN_MODELS_DIR`, or with runtime models
(`POST /v1/admin/models`), may need these edits. A file that breaks a rule
stops the server at boot, naming the model and the key. A stored runtime
model that breaks one is skipped at boot and on refresh, with the reason in
the log.

- **Fields litegen owns can't be allowlisted.** `extra_allowlist` may not
  name a field that says where a result goes, where it is stored, or whether
  the vendor publishes it. That covers `callback_url`, `webhook_url`,
  `notify_url`, `storage_uri`, `output_data_config`, `is_public` and
  `public`, and any key with `callback` or `webhook` in it. Case, `_` and `-`
  are ignored, so `isPublic` and `CallbackUrl` count too. Remove them. The
  shipped rows dropped `callback_url` (Vidu, MiniMax, BytePlus, Luma) and
  `isPublic`, `imageId` and `imageType` (Leonardo video).
- **A Leonardo video row can't allowlist `imageId` or `imageType`.** Leonardo
  video starts from the request's own image, which litegen uploads; an image
  id passed in `extra` would animate any image on the gateway's Leonardo
  account, whoever asked. Case, `_` and `-` are ignored here too
  (`image_id`). Remove them; send the start frame as a `first_frame` image.
- **Unknown keys are refused.** Every catalog object rejects a key it doesn't
  name, at any depth, so a typo (`max_lenght`, `extra_alowlist`) no longer
  loads silently. Watch for a description in a `{ … }` flow mapping that
  holds a comma: YAML ends a plain value at `, `, so quote the text
  (`description: "The rectangle to edit, sent drawn as the mask."`). A
  `provider_format` of `url` or `base64` takes no other key. `status:` is
  accepted and ignored: litegen derives it from the dates.
- **`needs_setting`** is optional: the name of a setting the model needs
  beside its provider's key ([above](#what-a-model-needs-beside-the-key)), as
  `GET /v1/providers` lists it under `settings`. A row for a model that writes
  to a bucket or runs only in a workspace should name it, or the model is
  offered to keys that can't run it. The admin API refuses a name the provider
  doesn't have.
- **A long prompt can be charged.** If your model's vendor bills text by the
  token, add `{ add_per_item_usd: 0.000005, per_item: prompt_tokens_over_1000 }`
  at the end of its `variable_pricing`: $5 per million tokens past a prompt's
  first 1,000, which are part of `base_cost_usd`. litegen estimates a token to
  every four bytes of UTF-8. Without the rule the longest prompt litegen takes,
  200,000 characters, is charged like a short one, and can cost you more than
  the image.
- **Type an extra a price reads.** A `variable_pricing` rule whose `when`
  reads `extra.<key>` needs that key typed in `extra_params`, and its value
  must be one the type takes (`"*"` for any value, or a range for a number).
  A price compares the value exactly, so `"true"` would never match `true`.
  The shipped rows type `fal/hyper3d-rodin`'s `addons` and Runway's
  `preciseEdit` and `draft`.
- **A price rule names a value the param takes.** The same goes for
  `resolution`, `quality`, `size` and every other param of the row:
  `resolution: 4k` on a row that lists `4K` never applied, so each 4K image
  was billed at the base price. A `size` is written as a request's is,
  `1024x1024`.
- **A `default` is a value the param takes**, on every param, not only on a
  typed extra.
- **A param takes some value.** A `size` whose `multiple_of` is 0, a range
  whose `min` is over its `max` and an empty `values` or `allowed` list are
  refused.
- **Every role can be sent.** A role's `min_count` is at most its
  `max_count`, `max_total` has room for every required role, and a
  `multipart` row's `field_map` names a field for each role.
- **`extra_params`** is optional for every other key. It types an
  allowlisted key with `kind: bool`, `int`, `float`, `string` or
  `string_array`, plus the usual bounds (`min`, `max`, `values`,
  `enum_values`, `max_length`, `max_items`, `pattern`, `default`). A key it
  doesn't type passes as any JSON, as before.
- **A `pattern` is enforced.** A string param's or typed extra's `pattern` is
  a regular expression, checked at load and matched anywhere in the value, as
  JSON Schema does. Anchor it with `^…$` to match the whole value.
