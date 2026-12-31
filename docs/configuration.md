# Configuration: where litegen reads its settings, and which one wins

litegen reads its settings once, at startup, from a config file and from
environment variables. This page says where it looks, which source wins when
two set the same setting, and how values are read. What the admin API and the
dashboard change while litegen runs is in
[gateway-settings.md](gateway-settings.md) and
[management-api.md](management-api.md).

## Every variable

They stand in `.env` beside `docker-compose.yml`, or in the environment. Most are settings of
the [config file](#the-config-file) too, under the name in the second column: a `LITEGEN__`
variable spells the setting's path, each `__` a level down. `litegen.example.yaml` has every
setting there is, and any of them can be a variable that way. Where the second column has a
dash, the variable is the only way.

### To begin with

| Variable | In the file | What it does |
|---|---|---|
| `LITEGEN__MASTER_KEY` | `master_key` | The administrator's key: every right on every route. Make a long one (`openssl rand -hex 32`). Without it a single-tenant server starts only where nobody else can reach it ([why](deploying.md#before-others-can-reach-it)). |
| `LITEGEN__SECRETS_KEY` | `secrets_key` | Encrypts the vendor keys and bucket keys in the database: 32 random bytes in base64 (`openssl rand -base64 32`). Without it none can be saved. Keep a copy apart from the database and its backups: nothing else can read them. |
| `LITEGEN__SERVER__PUBLIC_BASE_URL` | `server.public_base_url` | The address people and programs reach litegen at, `https://litegen.example.com`. Links to files and invitations and the MCP addresses begin with it, so it has its `https://`. Unset, they say `http://127.0.0.1:4000`, which works on the server itself alone. |
| `LITEGEN__OWNER_EMAIL` | `owner_email` | The only address that may make the first account, the Owner's ([accounts](accounts.md#the-first-account)). |
| `LITEGEN__PROVIDERS__MOCK__API_KEY` | `providers.mock.api_key` | Set to nothing, it turns the mock models on, which need no vendor and cost nothing: `LITEGEN__PROVIDERS__MOCK__API_KEY=`. |
| `LITEGEN__MODE` | `mode` | `single_tenant`, the default, or `hosted`, where anybody can sign up ([hosted.md](hosted.md)). |
| `LITEGEN_CONFIG_FILE_PATH` (or `LITEGEN_CONFIG_FILE`) | — | The config file, if it isn't `litegen.yaml` in the folder litegen runs in. `--config <file>` beats it. |

### Vendor keys

Each vendor's own variable, `OPENAI_API_KEY`, `FAL_KEY` and so on, is in
[providers.md](providers.md). A blank one counts as unset. `LITEGEN__PROVIDERS__<NAME>__API_KEY` does the
same for each, by the name its models begin with. Beside the keys:

| Variable | What it does |
|---|---|
| `OPENAI_API_KEYS`, `GOOGLE_API_KEYS`, `REPLICATE_API_TOKENS`, `FAL_KEYS`, `XAI_API_KEYS`, `DASHSCOPE_API_KEYS`, `TOKENHUB_API_KEYS` | Several keys that share the calls ([how](provider-config.md#api_key-api_keys)). |
| `OPENAI_API_BASE`, `XAI_API_BASE`, `TOKENHUB_API_BASE`, `DASHSCOPE_API_BASE`, `MINIMAX_API_BASE`, `BYTEDANCE_API_BASE`, `TRIPO_API_BASE` | Another address to call the vendor at: a proxy, MiniMax's host for China, Volcengine Ark, or `https://openapi.tripo3d.com/v3` for a Tripo key from mainland China. Other tools read `OPENAI_API_BASE` too: set for one of them in the same shell, it sends litegen's OpenAI calls, key included, to that address. |
| `DASHSCOPE_REGION`, `DASHSCOPE_WORKSPACE` | The region and workspace of an Alibaba key ([which](provider-config.md#alibaba-the-keys-region-and-workspace)). |
| `TENCENT_REGION` | Hunyuan's, `ap-guangzhou`. |
| `LITEGEN__PROVIDER_KEY_FILES` | Files that vendor keys may be [imported from](provider-config.md#importing-keys-from-a-file). |
| `LITEGEN__PROVIDERS__*` | Any other setting of a vendor: `LITEGEN__PROVIDERS__OPENAI__API_BASE` is `providers.openai.api_base` ([all of them](provider-config.md)). |

### Address, dashboard and sign-in

| Variable | In the file | What it does |
|---|---|---|
| `LITEGEN__SERVER__HOST` | `server.host` | Where it listens. `0.0.0.0` unless set: every address of the machine. `127.0.0.1` is this machine alone. |
| `LITEGEN__SERVER__PORT` | `server.port` | `4000`. |
| `LITEGEN__OAUTH__*` | — | Signing in with GitHub and Google: [five variables](accounts.md#signing-in-with-github-or-google). |
| `LITEGEN__AUTH__ALLOW_PASSWORD` | `auth.allow_password` | `false` leaves GitHub and Google alone. |
| `LITEGEN_CORS_ORIGINS` (or `LITEGEN__CORS__ALLOWED_ORIGINS`) | `cors.allowed_origins` | Web pages on other addresses that may call litegen from a browser, a comma list. None unless set. |
| `LITEGEN_DASHBOARD_DIR` | — | The built dashboard that litegen serves beside the API, at the same address. `dashboard/dist` unless set, where `npm run build` in `dashboard/` puts it, if it is there. The Docker image has one and names it. Blank: none, for a deployment whose web server has it (`deploy/Caddyfile`). A folder without an `index.html` stops litegen. The files are read at the start, so a new build takes a restart. |
| `LITEGEN__ALLOW_NO_AUTH` | — | `true` starts a single-tenant server without a master key where others can reach it ([when](deploying.md#before-others-can-reach-it)). |
| `LITEGEN__COOKIE_INSECURE_DEV` | — | `true` drops `Secure` from the sign-in cookies everywhere, for tests. Nobody else needs it ([signing in over plain HTTP](#signing-in-over-plain-http)). |
| `LITEGEN__DEV__*` | `dev` | [For local tests only](#the-dev-token-flags-local-tests-only). |

### Database, Redis and files

| Variable | In the file | What it does |
|---|---|---|
| `LITEGEN_DATABASE_URL` (or `LITEGEN__DATABASE_URL`) | `database_url` | The database: `postgres://user:pass@host/db` or `sqlite://path/to/file.db`. Without it, SQLite in `data/litegen.db` ([more](#which-source-wins)). |
| `LITEGEN_DATABASE_*`, `LITEGEN_DB_*` | — | The same in parts: host, user, password, name… ([scaling.md](scaling.md#database-postgres)) |
| `LITEGEN_REDIS_*` | — | A Redis for several servers ([scaling.md](scaling.md#redis)). |
| `LITEGEN_FAIL_CLOSED_RATE_LIMIT_ENFORCEMENT` | — | `true` refuses limited requests while Redis can't be reached ([scaling.md](scaling.md#when-redis-cant-be-reached)). |
| `LITEGEN_ASSET_DIR` (or `LITEGEN__IMAGE_STORAGE__LOCAL_DIR`) | `image_storage.local_dir` | The folder for results on litegen's own disk: `data/assets` unless set. |
| `LITEGEN_ASSET_RETENTION_DAYS` | `image_storage.retention_days` | How many days litegen's own disk keeps a file that nobody set a retention for: 7, and never fewer ([how long files are kept](storage-access.md#retention-and-deleting)). |
| `LITEGEN__IMAGE_STORAGE__BACKEND` | `image_storage.backend` | `s3` keeps them in a bucket instead, of any store that speaks S3 (MinIO, R2, Spaces). `local` is litegen's own disk, and what it is unless set. |
| `LITEGEN_S3_*` | `image_storage.s3` | The bucket: `LITEGEN_S3_BUCKET`, `LITEGEN_S3_REGION`, `LITEGEN_S3_ENDPOINT_URL` for anything but AWS, `LITEGEN_S3_ACCESS_KEY_ID` and `LITEGEN_S3_SECRET_ACCESS_KEY`. Without the two keys the AWS credential chain signs ([below](#which-source-wins)), and where that finds none either, LiteGen doesn't start. |
| `LITEGEN__STORAGE_ACCESS__*` | `storage_access` | Who may open results, and how long they are kept ([storage-access.md](storage-access.md#setting-it)). |

### Limits, logs and the rest

| Variable | In the file | What it does |
|---|---|---|
| `LITEGEN__DEFAULT_ORG_*`, `LITEGEN__DEFAULT_END_USER_*` | the same names | A budget for whoever has none: [organizations](hosted.md#before-anybody-can-sign-up-what-may-they-spend), [end users](management-api.md#end-users). |
| `LITEGEN__BACKPRESSURE__*`, `LITEGEN__SERVER__*`, `LITEGEN__MESH__*` | `backpressure`, `server`, `mesh` | How much runs at once, time limits, stopping, 3D files ([server limits](gateway-settings.md#server-limits-set-at-startup)). |
| `LITEGEN__CACHE__*`, `LITEGEN__RETRIES__*`, `LITEGEN__CIRCUIT_BREAKER__*`, `LITEGEN__COST_MARKUP_PERCENT` | the same names | Answers from the cache, trying again, leaving a failing model alone, and what you add to a vendor's price ([gateway-settings.md](gateway-settings.md#the-settings)). The dashboard changes them while it runs. |
| `LITEGEN__AUTH__RATE_LIMIT_PER_MINUTE` | `auth.rate_limit_per_minute` | How often one address may try to sign in, sign up or use an invitation or reset link in a minute: 30, all of them together. `0` turns the limit off. |
| `LITEGEN__LOGS__*` | `logs` | How long the request log is kept: for good unless set ([how to bound it](RUNBOOK.md#database-growing-what-grows-and-how-to-bound-it)). |
| `LITEGEN__WEBHOOKS__*` | `webhooks` | Where webhooks may point, and how long their log is kept ([webhooks](management-api.md#key-webhooks)). |
| `LITEGEN__OBSERVABILITY__*`, `RUST_LOG` | `observability` | The log and the metrics ([monitoring.md](monitoring.md)). `RUST_LOG` is `observability.log_level` under another name, and beats it. A blank one counts as unset, and so does one that isn't a level or a filter, with a warning. |
| `OTEL_EXPORTER_OTLP_ENDPOINT`, `OTEL_SERVICE_NAME`, `OTEL_RESOURCE_ATTRIBUTES` | — | Where traces go, and what they say they are from ([monitoring.md](monitoring.md#traces)). litegen refuses to start with an address it can't use. |
| `LITEGEN__MCP__*` | `mcp` | The MCP server ([self-hosting](mcp/self-hosting.md#configuration)). |
| `LITEGEN_MODELS_DIR` | — | The folder with the catalog of models. Unset: `models` where litegen was started, and without one the catalog it was built with, which a release has inside. The start says in the log which, and how many models it holds. |

## The config file

### Found in the working directory

Without a name (below), litegen looks in the directory it runs in for
`litegen.yaml`, or `litegen.<extension>` in another format it reads: `yml`,
`toml`, `json`, `json5`, `ini` or `ron`. It never takes the bare `litegen`,
which is the binary's own name in the Docker image (`/app/litegen`, beside
`/app/litegen.yaml`).

- **No file:** litegen starts on its built-in defaults and the environment.
- **One file:** it is read.
- **`litegen.yaml` and `litegen.yml`:** `litegen.yaml` is read, and a startup
  warning names `litegen.yml`.
- **Files in two formats** (`litegen.yaml` and `litegen.json`, say): litegen
  refuses to start and names them. Keep one, or name it.

### Named

| How | Example |
|---|---|
| `--config <file>`, `--config=<file>`, or LiteLLM's `-c <file>` | `litegen --config /etc/litegen/litegen.yaml` |
| `LITEGEN_CONFIG_FILE_PATH` | LiteLLM's `CONFIG_FILE_PATH`, with litegen's prefix. LiteLLM's bare name isn't read. |
| `LITEGEN_CONFIG_FILE` | The same setting, under the name the runbook once used. |

- A relative name starts in the working directory.
- A blank variable counts as unset, so compose's `${LITEGEN_CONFIG_FILE_PATH:-}`
  is harmless.
- If both variables are set to different files, litegen refuses to start and
  names both. `--config` beats them, and a warning names the variable it
  ignored.
- A named file must exist: otherwise litegen refuses to start, naming the file
  and what named it. (LiteLLM silently ignores a missing `CONFIG_FILE_PATH`.)
- The extension gives the format. A name with none, or with any other, is read
  as YAML, LiteLLM's format: a Kubernetes ConfigMap key such as `config` works.

`--config` is the only setting litegen takes as an argument. `litegen --version`
prints which one it is, with the commit it was built from
(`litegen 0.1.0 (b18f578)`), and `litegen --help` the usage. Any other argument,
such as LiteLLM's `--port`, stops litegen with exit code 2, rather than being
ignored. Every other setting comes from the file or a variable.

### A file that can't be read stops litegen

A file that is there but can't be used refuses to start, naming it, instead of
leaving litegen on its defaults (which would drop everything the file set, from
the bind address to the master key):

- a directory. Docker creates one when it mounts a file that doesn't exist on
  the host: `docker run -v ./litegen.yaml:/app/litegen.yaml` with no
  `./litegen.yaml`;
- a link to nothing;
- a file litegen may not read;
- a file that isn't valid in its format.

Links are followed, so a Kubernetes ConfigMap (`litegen.yaml -> ..data/litegen.yaml`)
works. The startup log says which file was read, or that there was none (at
info level: `config file: …`).

### Running it

- **From source:** copy `litegen.example.yaml` to `litegen.yaml` in the
  repository's root, beside `models/`, and start litegen there. From another
  directory, name both: `--config <file>`, and `LITEGEN_MODELS_DIR` for the
  models directory.
- **Docker:** mount the file as `/app/litegen.yaml`, or anywhere and name it:
  [the commands](deploying.md#one-container). With compose, the line for it is
  in `docker-compose.yml`. A variable beats the file (below), so what `.env` or
  `environment:` says of a setting wins over a mounted file's value. The image
  itself sets no litegen setting but where its models and its dashboard are.

### Hook paths

A hook's `path` (`docs/hooks.md`) starts in the folder of the config file that
declares it, as LiteLLM's custom callbacks do. For a `litegen.yaml` found in
the working directory, that is the working directory.

## `os.environ/NAME` in the file

A value in the file whose whole text is `os.environ/NAME` takes the text of the
environment variable `NAME`, as in LiteLLM:

```yaml
master_key: os.environ/LITEGEN_MASTER_SECRET
providers:
  openai:
    api_key: os.environ/OPENAI_API_KEY
hooks:
  - path: hooks/custom_auth.py
    env:
      ACME_TOKENS: os.environ/ACME_TOKENS
```

- It works anywhere in the file, in nested sections and lists too.
- The value is the variable's text exactly as written. An empty variable is an
  empty value.
- A variable that isn't set stops litegen, naming the setting, the file and the
  variable (never a value). A setting such as `storage_access.mode` must never
  fall back to its default unnoticed. (LiteLLM uses no value there.)
- References are read in the file only, not in variables.

In YAML, an unquoted value that looks like a number is a number:
`master_key: 0012345` is the number 12345. Quote such a value
(`master_key: "0012345"`), or take it from a variable with `os.environ/`.

## Which source wins

Lowest first. A higher source wins for each setting it sets:

1. The built-in defaults.
2. The config file, with its `os.environ/` references read.
3. The vendors' own variables: `OPENAI_API_KEY`, `FAL_KEY`, `REPLICATE_API_TOKEN`
   and the rest ([vendor keys](#vendor-keys)).
   A blank one counts as unset, so compose's `${OPENAI_API_KEY:-}` never blanks
   a key set elsewhere. Of two names for one setting, the later wins:
   `ARK_API_KEY` over `BYTEDANCE_API_KEY`.
4. `LITEGEN__` variables: `LITEGEN__PROVIDERS__OPENAI__API_KEY` sets
   `providers.openai.api_key`, each `__` a level down. An empty one counts as
   set: `LITEGEN__PROVIDERS__MOCK__API_KEY=` turns the mock vendor on. Only a
   blank `LITEGEN__MASTER_KEY` counts as unset, so compose's
   `${LITEGEN_MASTER_KEY:-}` never blanks the file's key.
5. litegen's own single-underscore names for storage: `LITEGEN_S3_BUCKET`,
   `LITEGEN_S3_REGION`, `LITEGEN_S3_ENDPOINT_URL`, `LITEGEN_S3_ACCESS_KEY_ID`,
   `LITEGEN_S3_SECRET_ACCESS_KEY`, `LITEGEN_ASSET_DIR` and
   `LITEGEN_ASSET_RETENTION_DAYS`; and `RUST_LOG` for `observability.log_level`.
   A blank one counts as unset.

The database and Redis come after these, from their own variables
(`LITEGEN_DATABASE_URL` beats `LITEGEN__DATABASE_URL`, which beats the parts and
the file): [scaling.md](scaling.md#connection-settings). While litegen runs,
what the admin API or the dashboard stored (provider configs, routes, gateway
settings) beats all of these.

With no database setting at all, the database is SQLite in `data/litegen.db`
in the working directory (`sqlite://data/litegen.db?mode=rwc`), beside the kept
files in `data/assets`, and litegen creates it, and its directory, on the first
start. In the Docker image that is `/app/data/litegen.db`, inside the
`/app/data` volume. The old default was `sqlite://litegen.db`, a file litegen
could not create: a `litegen.db` in the working directory is still used, with a
startup warning, until `data/litegen.db` exists. Any SQLite URL with
`?mode=rwc` creates its file and directory; without it the file must exist. A
SQLite database litegen can't open, or can't write when its migrations run,
stops it at startup with an error that names the file, and so does a file that is
something else. A database URL with
another scheme, such as `mysql://`, refuses to start, naming only the scheme
([scaling.md](scaling.md#connection-settings)). So does a Postgres database that
already holds another application's tables: litegen needs one of its own
([scaling.md](scaling.md#database-postgres)).

When a source hides a different value from a lower one, a startup warning
names both, never the values. For example:
`OPENAI_API_KEY is ignored because LITEGEN__PROVIDERS__OPENAI__API_KEY is set`,
or `providers.openai.api_key in litegen.yaml is ignored because OPENAI_API_KEY is set`.
A lower value that is blank, or the same, isn't named. What was saved on the
dashboard in place of another value is named too, in one line of each start:
`saved on the dashboard or through the API, and so in force instead of what
stands behind each: cost_markup_percent (LITEGEN__COST_MARKUP_PERCENT)`. To go by
the variable again, clear the field under Gateway → Settings, or press Reset
beside the provider or above the routes (`DELETE /v1/admin/providers/{name}`,
`DELETE /v1/admin/routes`).

A vendor's key can be saved in a second place, the page Providers, for the
organization alone. On a single-tenant server the line names those too: `providers.openai.api_key
(OPENAI_API_KEY; saved under Providers)`. The organization's requests go out on that
key. To have them go out on the variable's, remove it on that page
(`DELETE /v1/orgs/{org_id}/provider-credentials/{provider}`), or save the new one there.

S3 storage reads no `AWS_*` variable into the config. With no key set
(`LITEGEN_S3_ACCESS_KEY_ID` or `image_storage.s3.access_key_id`), the S3 client
takes its credentials from the AWS chain, in this order: `AWS_ACCESS_KEY_ID`,
`AWS_SECRET_ACCESS_KEY` and `AWS_SESSION_TOKEN`; then the profile `default` of
`~/.aws/credentials` (or of the file that `AWS_SHARED_CREDENTIALS_FILE` names);
then web identity, when `AWS_ROLE_ARN` and `AWS_WEB_IDENTITY_TOKEN_FILE` are set
(EKS); then a container or instance role. A blank key, secret or session token counts
as unset, wherever it is set, so `access_key_id: ""` in the file leaves the
chain to sign. With `image_storage.backend: s3`, litegen refuses to start:

- without a bucket (naming `LITEGEN_S3_BUCKET`);
- with a key but no secret (naming `LITEGEN_S3_SECRET_ACCESS_KEY`): the chain
  never fills in a configured key's secret;
- where neither you nor the chain has a key for it
  ([what to do](RUNBOOK.md#refuses-to-start-a-bucket-without-a-key)). A role that can't be
  asked yet is asked again for about 8 seconds first.

Each start asks the bucket once whether it is there and knows the key, and a
warning names what is wrong. It starts all the same, since a bucket that is
away comes back.

## How values are read

A variable's value is taken exactly as written: a key `0012345`, `True` or
`1e5` stays as it is. A setting that is a number or a switch reads it from
text:

- switches take `true` or `false`, `1` or `0`, `yes` or `no`, `on` or `off`;
- a whole-number setting refuses a fraction (`LITEGEN__SERVER__PORT=4000.0`);
- a choice takes one of its words, in any case: `LITEGEN__MODE=Hosted`;
- an address is written as a browser opens it, `https://` included:
  `server.public_base_url`, `image_storage.s3.custom_public_url`,
  `mcp.oauth.consent_url`, and the `api_base` of a vendor. The first two may have a
  path, and no `?` or `#`, since a file's name goes behind them;
- a value of the wrong kind, or out of a setting's range, stops litegen with a
  message that names the setting, what it takes, and the variable or the file it
  stands in: `backpressure.max_in_flight: 0`, a
  `cost_markup_percent` outside 0 to 1000, a `default_org_max_budget_usd` below 0
  or blank, an `image_storage.backend: minio`, or an `observability.log_level` that
  is neither a level (`error`, `warn`, `info`, `debug`, `trace`, `off`) nor a
  filter such as `info,litegen=debug`.

A section of the file with nothing below it (`providers:` alone) sets nothing.

The `model_routes` of the file are checked at startup as the admin API checks
its own: an unknown provider or strategy, a route with no deployments, or a
number out of range (`weight` 1 to 10,000, `max_retries` 0 to 100,
`timeout_seconds` 1 to 86,400) refuses to start, naming the route. A route that
names no model, or sends a provider a model it doesn't have, is named in a
warning ([Model routes](gateway-settings.md#model-routes)).

A blank `master_key` counts as none, in the file as in `LITEGEN__MASTER_KEY`.
With no key in either, requests in single-tenant mode need none, so litegen
refuses to start where the public could reach it (`LITEGEN__ALLOW_NO_AUTH`
below), and warns at every start anywhere else.

Such a server still keeps web pages out, since a browser on that computer reaches
it for every page that is open in it, wherever the page is from:

- what a page of another site sends is refused (403 `forbidden_origin`), unless
  `cors.allowed_origins` names the site. litegen's own dashboard, and whatever runs
  on another port of the same computer, may call it;
- what comes to a name that isn't litegen's is refused (403 `forbidden_host`). Its
  names are this computer's and those that only its own network has (an address, a
  container's `litegen`, `host.docker.internal`, `my-mac.local`), the host of
  `server.public_base_url` and those of `mcp.allowed_hosts`.

`curl`, the SDKs and other programs send no `Origin`, so only the second is theirs to mind.

Some settings are lists, and a variable gives them as a comma list, trimmed,
with empty items dropped:

| setting | variable |
|---|---|
| `cors.allowed_origins` | `LITEGEN__CORS__ALLOWED_ORIGINS=https://a.example,https://b.example` (or `*`) |
| `mcp.allowed_hosts` | `LITEGEN__MCP__ALLOWED_HOSTS` |
| `mcp.allowed_origins` | `LITEGEN__MCP__ALLOWED_ORIGINS` |
| `mcp.oauth.trusted_redirect_hosts` | `LITEGEN__MCP__OAUTH__TRUSTED_REDIRECT_HOSTS` |
| `provider_key_files` | `LITEGEN__PROVIDER_KEY_FILES=/run/secrets/litegen.env` ([importing keys](provider-config.md#importing-keys-from-a-file)) |

`LITEGEN_CORS_ORIGINS`, the same comma list, replaces the CORS list when set.
An origin is the scheme and the host of a site, with its port if it has one:
`https://app.example.com`, and each host by itself. One without `https://`, with a
path behind it or with a `*` in it lets no page in, and the start names it.
The other lists, `model_routes` and `hooks`, are set in the file only.

## A setting litegen doesn't have

A name in the file, or a `LITEGEN__` variable, that is no setting of litegen's
changes nothing, and a startup warning says so, naming it and where it is
written, never its value:

- `LITEGEN__STORAGE_ACCESS_MODE changes nothing: litegen has no setting storage_access_mode`
  (it is `LITEGEN__STORAGE_ACCESS__MODE`: two underscores for each level);
- `cashe.enabled in litegen.yaml changes nothing: litegen has no such setting`.

Read these after a change to the settings: one underscore short, the first of
them would leave every stored file as open as before. A few sections, such as
`storage_access`, `retries` and a hook's entry, refuse to start instead.

## Variables that only the environment sets

The ones with a dash in [the tables above](#every-variable) are read from litegen's
environment (or `.env`) and nowhere else. Written in the config file they do nothing, and
`os.environ/` can't feed them.

`owner_email` (`LITEGEN__OWNER_EMAIL`) and `dev.expose_reset_tokens`
(`LITEGEN__DEV__EXPOSE_RESET_TOKENS`) are ordinary settings since 2026-11-15: the
file or the variable sets them, read once at startup like the rest.

## Signing in over plain HTTP

The cookies of a sign-in to the dashboard are marked `Secure`: a browser sends
them over HTTPS only, and throws them away when they arrive over plain HTTP.
Then the sign-in is gone a moment later, and the sign-in page says so. Two
places do without the mark:

- **your own computer:** a page opened at `http://localhost:4000` or
  `http://127.0.0.1:4000`, which no network lies in front of;
- **an address you named yourself:** set `server.public_base_url`
  (`LITEGEN__SERVER__PUBLIC_BASE_URL`) to the plain address people open, such as
  `http://10.1.2.3:4000`. That is for a network you trust, and each start warns
  that whoever is on it can read passwords and take over sign-ins.

For everything else put HTTPS in front: with compose that is
[two lines in `.env`](deploying.md#https).

## The dev token flags: local tests only

`dev.expose_reset_tokens` (`LITEGEN__DEV__EXPOSE_RESET_TOKENS`) hands out
account-takeover tokens: the unauthenticated reset request
(`POST /v1/auth/password-reset/request`) answers with the reset token as
`_dev_token`, so anyone who knows an account's email can take it over.
`dev.expose_invite_tokens` (`LITEGEN__DEV__EXPOSE_INVITE_TOKENS`, deprecated)
adds `_dev_token` to the answer that makes an invitation, which carries the token
without it since 2026-11-15. Both are for local tests only. litegen refuses to
start (`FATAL`, naming the flag) with either one on:

- in hosted mode;
- on a bind other than loopback (`server.host`);
- with a `server.public_base_url` whose host isn't loopback, since a proxy on
  the same host forwards public traffic to 127.0.0.1.

On a loopback-only single-tenant server it starts, and logs a `SECURITY` warning
naming the flag.

Without `dev.expose_reset_tokens`, the self-service request stores nothing and
answers `{"ok": true}` either way. A reset link comes from an admin who outranks
the account, or from the master key: `POST /v1/users/{id}/password-reset`
([passwords](accounts.md#passwords)).

## `.env`

litegen loads a `.env` file from the directory it runs in (or the nearest
folder above it that has one) before it reads anything else, and the log says
which (`variables from /srv/litegen/.env`). A variable already
set in the environment beats the same one in `.env`.

Each line is `NAME=value`, with `export` before it or not:

- A value that holds a blank, a `#`, a `$`, a `"` or a backslash goes in single
  quotes, where nothing stands for anything else:
  `LITEGEN__MASTER_KEY='two words'`.
- One that holds a `'` goes in double quotes. In those, and in a value without
  quotes, `\\`, `\"`, `\'` and `\$` stand for the character itself, `\n` for a
  line's end, and `$NAME` or `${NAME}` for the value of another variable, set in
  the environment or further up in the file.
- A comment starts with a `#`, behind a blank or at the line's start.
- Of two lines for one variable the first counts, and the log says so.

A line that can't be read as it stands refuses to start, naming the file, the
line and the variable, never what it holds. That goes for a `$` that names no
variable, a quote nobody closes and a backslash at a value's end: read some
other way, a secret would lose its end, or the lines behind it, without a word.

## What needs a restart

The file and the variables are read once, at startup. A change to either takes
a restart: `SIGTERM` (what `docker stop` and Kubernetes send) or ctrl-c drains
in-flight requests first, within the shutdown grace (`server.shutdown_grace_secs`;
see [gateway-settings.md](gateway-settings.md#server-limits-set-at-startup)).
`SIGHUP` reloads nothing; it stops litegen at once, with no drain.

Routes, provider configs, gateway settings and runtime models can change while
litegen runs, through the admin API (`PUT /v1/admin/routes`,
`PUT`/`PATCH /v1/admin/providers/{name}`, `PUT /v1/admin/settings`) or the dashboard.
Every replica picks a change up within 15 seconds, or about a second with Redis
([scaling.md](scaling.md)).
