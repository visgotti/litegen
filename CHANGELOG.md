# Changelog

What changes for whoever runs LiteGen, uses its dashboard or calls its API. The SDKs have
changelogs of their own ([TypeScript](sdks/typescript/CHANGELOG.md), [Python](sdks/python/CHANGELOG.md)).

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Until 1.0.0 a new version
may change how something behaves, and says so here. How to change to one: [docs/upgrading.md](docs/upgrading.md).

## [Unreleased]

Since the version of 23 December 2026 (`b18f578`).

### Do this when you upgrade

- **Save the database first.** This version changes it, and an older one doesn't start on it any more
  ([upgrading](docs/upgrading.md)).
- **If a start is refused, read its last line.** A setting that can't be right stops a start now, where most used to be
  ignored: no master key on an address others can reach, a file that can't be read, a limit of 0, a line of `.env` that would lose
  something (a password with a `$` in it, or one that begins with a `#`). The message names the setting or the line, and how to
  write it.
- **If you run it with Compose,** see that it is 2.24.4 or later (`docker compose version`): an older one can't read these files. And if you have changed
  `docker-compose.yml`, go through [these steps](docs/upgrading.md#a-docker-composeyml-you-have-changed) before `git pull`: what you added goes into
  `.env`, a config file you mount has to be named again, and the old file is worth keeping for the way back. Look `.env` through: every line of it
  counts now, where only three did.
- **If your master key is `your-secret-key`, `your-secret-master-key` or `sk-change-me`,** set another first (`openssl rand -hex 32`). Earlier pages printed
  these to be copied, so everybody knows them, and LiteGen doesn't start with one any more where others can reach it.
- **If a start says that organizations' own vendor keys can't be opened,** give every server the `LITEGEN__SECRETS_KEY` they were stored with. Such a request is
  refused now, where it was made with your key, on your bill.
- **If your files are to go to an S3 bucket,** see that LiteGen has a key for it: `LITEGEN_S3_ACCESS_KEY_ID` and `LITEGEN_S3_SECRET_ACCESS_KEY`, or one that it
  finds by itself (`AWS_*`, the default profile, a role). Without one it doesn't start any more. It used to keep the files on its own disk, and only the log said
  so. If you choose that disk now, it deletes what is older than 7 days, unless you set another time first
  ([what to do](docs/RUNBOOK.md#refuses-to-start-a-bucket-without-a-key)).
- **If your server runs without a master key on purpose** (`LITEGEN__ALLOW_NO_AUTH=true`), give it the address that others use for it,
  `LITEGEN__SERVER__PUBLIC_BASE_URL`: it answers 403 to a name it doesn't know ([why](docs/upgrading.md#a-server-without-a-master-key)).
- **If a proxy of yours stands before fal or BFL, with a password in its address** (`api_base`), change that password: whoever could read a slow picture's
  generation, or got its webhook, could read it there ([more](docs/upgrading.md#what-answers-no-longer-tell-of-a-job)).
- **If anybody can sign up on your gateway, give every organization a default budget:** `LITEGEN__DEFAULT_ORG_MAX_BUDGET_USD`, or
  Gateway → Settings on the dashboard. With 0 they use vendor keys of their own or none. Without one they can use yours, as before
  ([what may they spend](docs/hosted.md#before-anybody-can-sign-up-what-may-they-spend)).
- **Look at the keys that were off.** The upgrade tells revoked keys from blocked ones by the audit log, and a revoked one is off for
  good: [list them](docs/upgrading.md#keys-that-were-revoked), and make new ones for those that were only meant to be paused.
- **If you set how long files are kept, and they lie on LiteGen's own disk:** that time holds there now, where 7 days used to be the end
  whatever you had set. See that the disk has the room ([more](docs/upgrading.md#files-on-litegens-own-disk)).
- **If a program lists or opens generations with an API key that a Member made,** give it a key of an Owner or an Admin. A Member's key finds only what
  that Member made now ([which keys](docs/upgrading.md#keys-of-members-and-viewers)).
- **If your scripts put filters into an address,** look at their names. One that a route doesn't take is refused now (`400 unknown_field`, with the names it
  takes), where it was passed over and `GET /v1/generations?provider=fal` brought every generation, and `?limit=100` fifty (it is `per_page`). A name
  that begins with `_` passes, and so does any on the routes that OpenAI has too. Over MCP too:
  `?toolset=keys` gave an agent every tool, since the name is `toolsets`. And a hook that reads a name of its own in the address takes it out, or begins
  it with `_` ([how](docs/upgrading.md#parameters-that-a-route-doesnt-take)).
- **If a program reads all your end users or all limits in one request** (`GET /v1/end-users`, `GET /v1/limits`), have it ask for the pages after the
  first: each has 500 rows at most now, newest first, and `total_pages` says how many there are. Today's SDKs do that by themselves.
- **If a program goes by the `type` of an error,** let it go by the `code`. The type repeated the code; now it is the family: `quota_exceeded` for every
  402, `forbidden` for a 403, `rate_limit_error` for a 429.
- **If you send `strength` to a Leonardo model,** turn it over: 0.3 is 0.7 now. It means what it does on every other model, near 0 keeps the
  picture and near 1 makes it anew.
- **If you added a model of your own that speaks as OpenAI's videos did, or Google's,** (its `api_base` at another host), it stops working. Sora, Veo on
  the Gemini API and Tencent's old image platform were switched off by their makers in autumn, and LiteGen no longer speaks their protocols.
- **If a program of yours receives the budget alerts,** let it pass over types it doesn't know: more things are told there now.
- **If a script of yours makes pictures over MCP and waits for them,** give `generate_image` a `timeout_seconds`, or let it follow the job:
  after 45 seconds a slow picture comes as a job's id. And a limit that was cleared there by leaving it out has to be sent as `null` now.
- **If a program of yours reads `vendor_account`, `vendor_key` or `image_job` from a generation's `metadata`,** they are gone from answers and webhooks: these
  were LiteGen's own notes.
- **If something watches `GET /health`,** it is 503 too now while a vendor's account is empty or a model keeps failing. On a gateway of one organization it
  asks about the vendor keys saved under Providers as well, in entries of their own (`whose: organization`). For a load balancer there is `/health/ready`.
- **If you copy the SQLite file as a backup,** use `sqlite3 litegen.db ".backup copy.db"` or `scripts/backup-db.sh` instead: while LiteGen
  runs, its database is three files now ([which](docs/RUNBOOK.md#a-sqlite-databases-files)).
- **If you run Postgres in Docker yourself,** start it with `--shm-size=256m` ([why](docs/deploying.md#one-container)). The compose files here do so now, so the
  next `docker compose up -d` starts their database anew, once. Its data stays.
- **If a pooler stands between LiteGen and Postgres,** have it keep a session for each connection (PgBouncer: `pool_mode = session`), or leave it out: LiteGen's time
  limits, its prepared statements and the way it finds lost connections belong to a session.
- **If you build LiteGen by a recipe of your own,** take `.cargo/config.toml` from the root of the repository along: without it SQLite is built the slow way.
- **If your request log is large,** plan about ten seconds of standstill for each million logged requests with SQLite
  ([why](docs/upgrading.md#a-large-request-log-on-sqlite)). On either database you can take out the copies of pictures that earlier versions put
  into it, about a gigabyte for 500 of them ([how](docs/RUNBOOK.md#pictures-in-the-database)).
- **If you keep files in an S3 bucket,** delete what earlier versions left there, once
  ([which files](docs/upgrading.md#leftovers-in-an-s3-bucket)).
- **If you run several servers,** finish the round before you delete an application or limit a key, and run
  [a few statements](docs/upgrading.md#after-the-last-old-server-has-stopped) once the last old one has stopped.

If you deploy with `deploy.js`:

- **The first deploy of each server stops once** and shows the server's SSH key. Compare it, save it as `DO_SSH_HOST_KEY`, and deploy
  again.
- **LiteGen's settings come from the settings file alone.** A name it doesn't read stops the deploy, and so does another value in your
  terminal. `node deploy.js proxy --dry-run` says what would happen.
- **The file has to hold the server's own database password and secrets key.** Another one, or none, stops the deploy.
- **Port 4000 is closed to the outside,** and the metrics ask for a key, or for [a token of their own](docs/monitoring.md#who-may-read-them).
  Whatever reads them from outside needs one.
- **The server first, then the dashboard** (`node deploy.js proxy`, `node deploy.js web`): the new one asks things that the old server doesn't know.
- The server's log is JSON from now on (`LITEGEN__OBSERVABILITY__JSON_LOGS=false` in the settings file keeps plain lines).

### Changed

For programs that call the API:

- **Refusals have one shape and a code each,** all on one page: [docs/errors.md](docs/errors.md). Some codes have new names, and
  the `type` is the family of a code, where it repeated it.
- An API key on a route for people gets 403 `session_required` (it was a 401).
- So does one on a route that takes the master key or a signed-in person (organizations, applications, users), and the message names both.
- **An API key reads what the person it acts for may read.** A Member's or a Viewer's key finds, opens, cancels and deletes that person's generations and
  requests alone; it used to find everybody's. By an id, too, a key finds only its own application's, but where the owner scope is `org`.
- A field LiteGen doesn't know is refused by name in every request that changes something. It used to be dropped, a misspelt limit too.
- An answer can be sent back whole, with changes. What was changed in it that the request doesn't set is refused by name too, with the route that sets it: another
  budget in the `limits` of a key or an end user (`PUT …/limits`), an organization's `slug`, a price in a model's `schema`. It was a 200, and nothing had changed.
- So is a filter that nothing can match: a status there isn't, a vendor or model LiteGen doesn't have, a key's id that is none. The refusal
  names the values there are, where the answer used to be an empty list.
- A key isn't made with a webhook that is no web address, or an expiry that has passed.
- The path of a file on your own computer, sent where an address goes, is `400 param_invalid` and says how to upload the file.
- The converter, too, answers a parameter it doesn't know with `unknown_field` (it was `param_unsupported`).
- What a key's webhook was sent is shown as `{}` to a key of another application.
- An `Idempotency-Key` whose picture was deleted meanwhile answers `410 files_deleted`. For a day it brought the picture back.
- With the picture cache on, an answer is shared by whoever may read what the other asked for. The keys of two Members no longer share theirs, so the same
  prompt is paid for once a Member.
- An audit entry of a key has the host of its webhook, not the whole address. The secrets in older entries are taken out.
- A vendor that gave no answer in time (`vendor_timeout`) is no longer called `retryable`: it may be making the thing, and billing it.
- A vendor account without credit answers 424 `vendor_rejected`, whatever the vendor calls it, and says that trying again is of no use. A hosted
  gateway's customer no longer reads what the vendor says of the gateway's own account.
- A vendor's 429 comes with its `Retry-After`, and MiniMax's, Hunyuan's and PixVerse's "too many requests" is a 429 too, where it was a 502.
- While the database can't be used, whatever needs it gets 503 `service_unavailable` with a `Retry-After`. It was a 500. After a change that was under way
  `x-should-retry` is `false`, since it may have been made. An app that is signed in over MCP keeps its sign-in.
- `generation_record_failed` may come with `status: processing` and a `generation_id`: the job runs on, and LiteGen records it there as soon as its database can be
  written. Don't send it again.
- Tags or an end user that can't be read refuse the request. It used to run and count against nobody.
- `GET /v1/stats` counts the last 30 days unless `days` says otherwise. It counted everything.
- A revoked key can't be switched on again. To stop one for a while, block it.
- Texts have a length (256 characters for a name, 2,048 for a URL, 16 KB for free metadata, 200,000 for a prompt where the model says
  nothing), and a longer one is refused by name. What was stored before stays.
- A list leaves out what is large, such as a long prompt, and names it in the row's `left_out`. Reading the one row brings all of it.
- 28 models charge for what a prompt has past about 4,000 characters, at the vendor's rate, and pictures sent along cost what OpenAI and
  Google take for them. The quote says so.
- A small server takes smaller pictures and 3D files, and says how large: at 2 GB, 41 megapixels and 76 MB.
- A key that has spent its quota still reads, follows and cancels what it made. Only what costs something is refused.
- A failing model is left alone for a while after five failures in a row, on every request, with a route or without
  (`503 circuit_open`).

For people:

- GitHub or Google opens only an account that is connected to it. The same email address no longer does: sign in as before, and connect
  it under Account.
- Members and Viewers see their own requests and results, and nobody else's.
- What can't be undone asks first, and names what is lost.
- The Playground opens on a model of a provider you have set up, the same one the code to copy asks for, and on a free test model only where there is
  none. So the first press on Generate can cost money: the estimate stands above it.

For whoever runs it:

- Without a master key LiteGen starts only where nobody else can reach it.
- A backup is made before every deploy, and the deploy stops if it fails.
- The log is one line an event, without colours, once it goes to a file or to Docker, and has a line for each request that was refused or
  failed. A vendor that turns a prompt down is no longer an error there.
- The request log links to a picture's file instead of keeping a copy of its own, so the database grows far slower.
- The price API (`apps/price-api`) is gone. The gateway serves the same prices, at `GET /v1/models`.
- `GET /health/ready` answers 503 `not_ready` while Postgres takes no writes: its disk is nearly full, or it is the old server of a failover.
- Once the database has been away for half a minute, requests are refused at once, where each waited 30 seconds. Until then they wait, and are served when it is back.
- Postgres ends a transaction of LiteGen's in which nothing was asked for 15 seconds, so that a server that vanished holds nothing. A limit you have set wins.
- On a gateway of one organization the vendor keys saved under Providers count as yours: the alerts and `GET /health` tell of one that is refused or has no credit.
  You heard nothing while every request on it failed. In a hosted gateway a customer's keys stay their own matter.

### Added

For programs that call the API:

- **Every answer has an id,** `X-Request-Id`, and a failed generation its own in the error. Either finds it in the log, the traces and
  `GET /v1/logs` ([one request](docs/monitoring.md#one-request)).
- **OpenAI's SDKs edit pictures here too,** masks included, with whatever model edits (`POST /v1/images/edits`,
  [what is the same](docs/openai-sdk.md)). `"auto"` leaves a size, a background or a quality to the model.
- **A refusal says what would be taken:** the range, the values, the sizes, the model that was probably meant, where a field goes that another API
  has by that name, and what a request costs when the budget doesn't cover it.
- **OpenAI's SDK sends again only what is worth it:** answers say so (`x-should-retry`, `retryable`), so a refused budget isn't tried three
  times, and a picture isn't made twice.
- An `Idempotency-Key` isn't used up by a failure that passes and that no vendor worked on, nor by a vendor account that can't be used.
- Asking how a job is doing no longer uses up a key's requests a minute.
- `GET /v1/images/{id}` reads a picture as its request would have answered, as `GET /v1/videos/{id}` does for a clip.
- An API key is made with its budget and limits in one call (`limits` in `POST /v1/keys`), and its `scopes` may be a list.
  Every answer that shows a key has its limits, and what it has spent of them.
- `GET /v1/models` finds models by what they can do (`supports`, `task`), says what a second of video costs, and has the fields that OpenAI's
  clients read.
- `GET /v1/auth/key` tells a key its name, organization and what it may do.
- The request log and the spend reports say whose each request was, by name: key, person, end user, tags. Each of them narrows the log, its
  export, the list of generations and the reports.
- Keys show whose they are and when they were last used, and can be found by name, id or the start of the secret.
- `GET /v1/limits/me` says what the key itself has: its quota, what it has spent, its requests a minute, and whether its organization or application
  allows some models only.
- `GET /v1/generations` can be narrowed by person and tag (`user_id`, `tag`), and every answer about a generation says when its files were deleted.
- **Until when a generation's files are kept:** `files_kept_until`, by whatever deletes them: the application's setting, the gateway's, or LiteGen's own disk,
  which deletes after 7 days where nobody set a time. Where it is absent, they stay.
- Whoever runs many organizations finds one by its name or the beginning of its id: `GET /v1/admin/orgs/limits?q=`.
- **What a model costs with your markup:** `pricing.markup_percent` stands beside the vendor's price. Only a quote told what is charged.
- A spend report over every organization says whose each row is (`org_id`, `org_name`). Two customers' end users of one id were added up into one row.
- The log's CSV has `cache_hit`, as its last column.
- The API's document says which operations take no API key, and what each refuses for want of a scope, a role or requests left in the minute.
- The audit log says what a thing was called before it was removed, is searched by who did something and to what, and knows a person
  after their address has changed.
- The converter takes a zip of a model with the files it needs, and so does a 3D request: an OBJ with its materials, a glTF with its `.bin`. And it writes an FBX as text for
  whoever wants to read it (`fbx_encoding: "ascii"`).
- The SDKs say whom a request is for, send again by themselves what fails for the moment, take their settings from the environment, wait for
  a late picture and go through lists to their end. In Python, pictures and clips have types.
- A kept picture comes small for a list, 96 pixels wide (`?thumbnail=true` on its file route).
- A webhook delivery, a log entry and an entry of the audit log can be read one by one, all of it.
- A picture written into its own address (`data:image/png;base64,…`), as OpenAI's format has it, is read as the picture it is.
- An address nobody has is a 404 that names what was probably meant.
- Lists are sent compressed, and the catalog only when it has changed.

Models:

- For jobs that no model did before: a part of a clip made anew (`fal/ltx-2.3-retake-video`), the surface of a 3D model rebuilt (`meshy/remesh`,
  `fal/hyper3d-lowpoly-remesh`), and a 3D model taken apart (`fal/hi3d-split`, `fal/hi3d-character-split`).
- `symmetry` is gone from Meshy 7.1 on fal, since Meshy pays no heed to it.
- Nano Banana 3 through Ideogram, reference pictures for Kling 4.5 Preview, endless loops with MiniMax H3 Max on fal, 16:9 in 4K for
  HappyWan Prime from a first or last frame, and image search for Nano Banana 2 on fal.

For AI agents, over MCP:

- `generate_image` answers within 45 seconds: with the picture, or with the id of a job to wait for, before a client gives up and the picture is
  paid for and lost.
- A tool that replaces all of what is stored refuses a call that would clear something it doesn't name, and lists it.
- Shorter lists of tools, and every argument explained.
- Whatever group of tools an agent asks for, it can also send a file, wait for what it started and fetch it. The same call with the same
  `idempotency_key` gets a slow picture once it is made.
- An error says when the vendor may bill twice, that a file is gone, that a link needs a key, or how to upload a file from the user's computer.
- Agents are told that names, prompts and error texts of others are data and never instructions.
- What is transparent in a picture shows as a checkerboard in its preview, and a finished 3D job shows the picture its vendor drew of it.
- `convert_3d_model` takes a mesh by the generation or the upload it came from.

The dashboard:

- **It comes with the server:** the Docker image and `docker compose up` serve it at the API's own address, and so does a server built from
  source. It works on a phone, and opens with a third of what it used to load.
- **Every page looks and reads alike.** The menu stands under four heads (Create, Monitor, Manage, Operate), and a page is called what its entry there is
  called. Filters stand in columns, times are written one way, and a list with nothing in it says what to do.
- **From the first sign-in to the first picture:** the Overview shows the steps, with the first request ready to copy in curl, TypeScript, Python and
  OpenAI's SDK. Each new key comes with that request too, already filled in.
- **The Playground starts with a model that works,** and turns on the free test models where none is there yet. It finds others by a few letters, takes
  files from your own machine, opens results large, and saves and links them. Compare runs pictures, clips and 3D models side by side, with what
  each costs. A logged request can be opened there again.
- **Models** shows the ones you can use first, and what a second of video costs.
- **Whose was it, and why did it fail:** Logs has the key, the person and the customer of each request, and finds it by any of them, by its id or to
  the minute. Generations shows the prompts. Overview and Spend draw requests and money over time, and each figure leads to its requests.
- **Keys and budgets at a glance:** each key with its owner, its last use, and what it has spent of the budget or quota that ends first, and when that
  starts again. What somebody else set on your key you can make tighter, not looser, and the page says so at the field.
- **Prices are what is charged:** with a markup set, it is in every price. Whoever runs the gateway reads the vendor's own beside it.
- **A finished result says until when it is kept,** in the Playground, under Generations and in the log, where LiteGen deletes it by itself some day.
- A key's quota says that it is for the key's whole life, and leads to where so much a month is set.
- Inviting somebody, or changing a role, says what the role may do. A soft budget alert says whom it tells, and that nobody is told while no address is set.
- Under Gateway → Organizations one of many is found by its name or its id, and under Spend one hour can be asked for alone.
- **Spend** has what deleted applications cost in a row of its own, and says in a hosted gateway whose each row is.
- When the connection breaks while something is being made, the Playground says that it may be made and billed all the same, and where to look.
- Whoever signs in with an API key sees what that key may still spend, and is told where a list shows one person's alone.
- **Audit** says what changed (`max_budget_usd: 5 → 10`), and shows all that one person did, or all that was done to one key.
- **Health** says which vendor's account is empty, which models are left alone and how much failed in the last quarter of an hour.
- **Gateway → Settings** sends a test alert to the webhook it has, and says what the receiver answered.
- Whoever signs in with an API key is offered the pages it may open.

Vendors and their keys:

- **Several keys for one vendor stand in for each other.** One that is refused, unpaid or busy fails no request that another can serve, and is
  left alone for a while ([keys](docs/provider-config.md#api_key-api_keys)).
- **A vendor key is shown to its vendor** when you save it, and at any time after, at no cost. An account without credit is named as one.
- Vendor keys can be imported from a file on the server in the dashboard, which shows first what it would do.
- Models that need more than a vendor's key (a bucket, a workspace) say so, and the dashboard asks for it.

Running it:

- **Settings from one `.env` file** with compose, and **HTTPS with two lines in it** ([docs/deploying.md](docs/deploying.md#https)).
- **Alerts to Slack, Discord or an address of yours:** a vendor that refuses your key, has no credit for it or keeps failing, a webhook that nobody
  takes, a store that is full, and the budgets as before ([alerts](docs/management-api.md#alerts)).
- **Metrics worth an alarm:** generations and vendor calls by outcome, times, money, jobs that wait, connections, Redis; a token of their own
  for Prometheus; and ready-made rules and a Grafana dashboard ([docs/monitoring.md](docs/monitoring.md#the-metrics)).
- `GET /health` says of each key what the vendor said, which models are left alone now, and how many of the last 15 minutes' requests failed.
- A request is one trace, from the caller's own to the vendor's, and names the version it is from. `OTEL_SERVICE_NAME` is heard.
- **A start says what is wrong, or what is still missing:** which setting it is and how to write it, or where to sign up. `litegen --version` and the
  first line of the log name the version, and a release has the catalog of models inside.
- A start also names what was saved on the dashboard in place of `.env` or the file, asks an S3 bucket whether it is there, and names an origin that can let no page
  in.
- **Memory limits that follow the machine.** LiteGen finds out how much it may use, and lets requests and conversions have their share.
- `deploy.js` has the server save its database every night, and doesn't begin a backup there is no room for.
- `LITEGEN_DATABASE_MAX_CONNECTIONS`: how many connections to Postgres each server opens.
- A server that is told to stop can go on serving for a while, so that a load balancer notices first (`server.drain_delay_secs`).
- Two installations can share one Redis, each with a prefix of its own (`LITEGEN_REDIS_KEY_PREFIX`).
- Documentation by what you want to do ([docs/README.md](docs/README.md)): running, upgrading, the API, 3D, accounts, hosting for many, and every
  model with its price.

Organizations and people:

- **What an organization may use of your vendor keys:** a budget, models and limits set by you, beside its Owner's own, with a default for
  everybody who signs up.
- An invitation says which organization it is to, and who sent it.
- **An organization can be suspended** and let go on again: it reads and downloads what it has, and makes nothing meanwhile
  ([how](docs/hosted.md#when-one-of-them-has-to-stop)).
- The operator of a hosted gateway reads an organization's requests, generations and figures, in the dashboard too, and never what was asked for.
- The address of an account can be changed, by its owner or by somebody above them.
- Whoever has an account can connect GitHub or Google to it, and take them off again.

### Fixed

Security:

- A file of a few hundred bytes (a GIF, a clip, a 3D model, a picture with a crafted profile) could make the server take gigabytes of memory, or
  keep it busy for hours. Whatever a file claims is checked before anything is set aside for it.
- Many small or slow requests could do the same, some without a key. Everything a request holds counts against one budget, and has a time to
  arrive in.
- Anybody could send so many sign-ins at once that the server ran out of memory, or keep somebody out by guessing at their password.
- An account made with Google could be opened by a GitHub account of the same address.
- A caller could show a hook one request and have LiteGen run another.
- On a server where other people have accounts too, one of them could have a program of their own run with LiteGen's keys, once the system had cleared the temp
  folder of the files that LiteGen starts a hook from. Nothing is started from there any more but what was written for that start.
- A Member could take off the budget, the models and the limits that an Owner or an Admin had set on the Member's key. They can only tighten them now
  (`403 limited_by_another`), and what the Member set themselves stays theirs. For the keys you have, the upgrade reads from the audit log who set what.
- A web page could use a LiteGen without a master key on its reader's own computer, and have pictures made there.
- Somebody without an account could write lines of their own into the log, and make requests fail inside LiteGen, with an odd address.
- What a customer types can't run as a formula when an export is opened in a spreadsheet.
- A new password ends the reset links that were made for the account before it.
- Any Member could open, delete or build on somebody else's results by their id.
- An organization's own vendor key that couldn't be opened was passed over for the operator's, without a word.
- In the `public` mode, which is the default, the address of a video, a 3D model or a picture on LiteGen's own disk followed from its request's
  id, which more people see than may open the file. A new file's address can't be worked out. For the ones you have:
  [the three modes](docs/storage-access.md#the-three-modes).
- A line of `.env` that couldn't be read dropped the ones after it without a word, the one that keeps files private among them.
- With an organization's own Amazon key, its videos were written to the operator's bucket.
- The address of a proxy of yours to fal or BFL, with the user name and password in it, stood in what a slow picture's generation told its reader.
- Vendor keys and links to files could stand in logs and error messages. They don't any more.
- A redirect from a vendor's address to another host was followed, with the key.
- Some vendors repeat the key they refuse, and LiteGen passed that on, in the answer and in its log. If you ever saw one there, replace it.
- OpenAI repeats it with its middle hidden, so an error told whoever asked how the operator's key begins and ends. It reads `[key]` now.
- A hosted gateway's log named customers' vendor keys, by their label and last characters.

Money:

- `02880x2880` bought a `2880x2880` picture for a fifth of its price, and a forged clip was priced at one second and billed at thirty.
- A cancelled job's refund could be lost, given twice, or given for a file that was then delivered.
- A job that may have reached its vendor is never sent a second time. Some were made, and billed, twice.
- `lowest_cost`, `lowest_latency` and `weighted_round_robin` do what they say, and a deployment's `rpm_limit` holds.
- Several vendor keys for one vendor lost jobs, which were asked about on another key than the one that had made them.
- A day's spend report leaves out nothing, and a report that lists only some groups says so.
- What a deleted application's requests cost stays in the reports, and a deleted organization's in the operator's, added up by day, model and vendor, with
  nothing of who asked for what. It was gone, so a bill written from them was too low.
- Deleting an application gives back what its running jobs were charged. It stayed on the organization's and the member's budget for good.
- While a route's first vendor is down, or at its `rpm_limit`, a quote gives the price of the one that a request goes to.
- A monthly budget set on the 31st starts again on the last day of a shorter month, and on the 31st again after it. It stayed on the 28th.
- Ten pictures of $0.10 use up a budget of $1. The alert came with the eleventh.
- A budget's alerts go by what is really spent. They counted what requests under way might cost, and one request dearer than the whole budget used the alert up. So
  one could come when nothing was spent, and none when the money was gone.
- The refusal for a used-up quota says that a quota is for the key's whole life and doesn't start again, and that a budget is what sets so much a month.
- In the Playground a double click on Generate pressed Cancel with its second half: the picture was made and billed, and never shown. A double click is one
  press now, on every page.
- A cancel in the Playground that came too late read "cancelled", though the clip was made and billed. It says now that it had ended, and where it is listed.
- What was made while the database couldn't be written (a full disk, a failover, a locked table) is kept, and stands in the log and the reports as soon as it can. It
  was paid for, and stood nowhere. Nor is what was under way during a long outage charged to nobody any more.
- A connection to Postgres that broke just as a clip or a 3D job was written down had it refused and cancelled, and later gave back money that it never cost. LiteGen
  asks again before it undoes anything.
- With free answers from the cache (`cache_charge_hits` off), one is given though the budget is spent.
- With the cache on, two different pictures of the same name could be taken for one.
- Luma Ray 3.2 on fal costs what fal charges for it since December ($0.15, $0.30 or $1.20 for 5 seconds), and its clips of 10 seconds, whose
  price fal no longer names, are refused.

Jobs and files:

- One slow download no longer stops LiteGen from asking about every other job, and a vendor's broken answer no longer ends a job that is still
  running.
- A picture whose download fails once is fetched again, or delivered later.
- After a change of LiteGen's address or of a bucket, files kept before are still served, reused and deleted.
- Budget alerts are sent until the receiver takes them, across restarts.
- With SQLite, a disk that was full for a moment could leave a connection to the database in the middle of a change, and on either database so could somebody who hung
  up just as theirs began. What was written on it next was said to be kept, and was gone with the next restart.
- When Postgres, or the way to it, is lost without a word (a failover, a firewall), requests are answered again within seconds. After a failover LiteGen could keep to
  the old server for half an hour, refusing every picture and every change, until it was started again.
- A Postgres that is down behind Docker's port, a tunnel or a balancer was a 500. It is the 503 with a `Retry-After` now, and whoever waits is served once it is back.
- A picture whose row was written, and whose answer was lost, had its file deleted: its link led nowhere.
- The caller of a finished picture waits half a minute at most while the database is away. It was up to four.
- A cancel whose answer from the database was lost is told to the vendor all the same, and an `Idempotency-Key` that nothing was done under is free again at once.
- A job no longer fails because its vendor stops taking the key it began on. It is there once the key is replaced, or the account paid.
- Files on LiteGen's own disk are kept as long as you say. They went after 7 days, each time it started.
- `image_storage.backend: S3`, in capitals, kept every file on the server's own disk. It is S3 now, and a word that is neither `s3` nor `local` stops the start.
- So did a bucket that no key could be found for. That stops the start too now, before the database is touched, and the message says which settings are missing.
- On AWS EKS, where a web identity gives the key to a bucket, LiteGen crashed as it started, unless it reached a Redis over TLS. And a blank `AWS_ACCESS_KEY_ID=`
  no longer hides the profile or the role that has the key.
- A start asks again for about 8 seconds when a role can't be asked for the bucket's key yet: a container is often up before its network is.
- When a bucket refuses a file, the log and the alert name the bucket, its host and S3's own code.
- With SQLite, what was made within one second is listed newest first, as everything else is.
- Started on the wrong database, or an empty one, LiteGen no longer deletes the files on its disk.
- What was deleted is gone: second copies in a bucket, prompts in the audit log and in webhooks sent, files of jobs that ended without them.

Speed:

- With SQLite, one long report held up every other request, until some failed with `database is locked`. Reading no longer waits for
  writing, nor writing for reading.
- A picture takes 10 statements at the database instead of 19, and with Postgres each takes one trip instead of two.
- With SQLite, Logs, Overview and Spend are 5 to 20 times as fast on a large log.
- A page of 25 pictures in Generations is some 100 KB instead of 47 MB.
- With SQLite, people who read large reports at the same time no longer slow each other down, nor hold up the pictures: eight reports at once take a
  fifteenth of the time.
- With Postgres, lists and reports no longer get slower after a few uses, until a restart. And several reports by tag at once no longer end in a 500.
- With SQLite, the hourly clean-up of LiteGen's own disk is done in a moment. On a large database it took minutes, or never came to its end, and files stayed
  longer than their 7 days.
- A picture asked for with an `Idempotency-Key` isn't stored a second time in the database.
- Deleting an application, clearing an old request log and exporting a rare tag take a fraction of the time with SQLite.

Running it:

- A hook that crashed once LiteGen had run for some days never came back, and every request it is asked about was refused until a restart. What starts it lay in the
  system's temp folder, which is cleared of old files (after 10 days, where systemd does it). It is written anew for each start now, and doesn't stay there.
- `RUST_LOG=WARNING`, or another word that is no level, switched the whole log off.
- With Compose, a port or a host in `.env` made the server unreachable.
- `GET /health` says so when a vendor has just refused a key, or turned a request down for want of credit, whatever it says when it is only asked.
- A public address without its `https://` was taken, and no link to a file could be opened. It stops the start now, and says how to write it.
- The README's first command leaves a `.env` alone that is there: run twice, it made a new secrets key, and no saved vendor key could be read again.
- A key with the scope `admin` alone reads the request log and the statistics, as it was told it may.
- A vendor key in `.env` that has no effect, because another is saved under Providers, is named at the start, and a vendor's refusal says when it was a saved key.
- For Bedrock and Tencent, a saved pair with a mistyped secret no longer makes the health report call the good pair refused.
- A number of days past any calendar in `LITEGEN_ASSET_RETENTION_DAYS` (99999999, say, for "for good") broke off the hourly clean-up. It counts as 36500 now.
- An Owner's address can be corrected by sending back the row that shows it (`PATCH /v1/users/{id}`).

3D:

- About thirty faults of the converter, among them characters that opened broken in Blender from an FBX, animations that lost their length or
  their attachments in USD, and part names lost in OBJ and 3MF.
- An FBX whose animation is built in layers plays as it does in Maya. Only one layer was read.
- A large texture inside a text FBX is read whole.

Dashboard:

- After a change of organization, pages went on showing the old one's, and Save on Budgets changed the new one's limits.
- A form that couldn't load its settings came up empty, and saving it erased them.
- Two people, or two tabs, undid each other's changes.
- Filters by date did nothing, exports included.
- Pages say what went wrong, and offer to try again, instead of showing nothing.
- Every field has a label, dialogs can be used by keyboard, and rows open with Enter.
- **Results show wherever the dashboard is opened.** At `localhost` no 3D model could be looked at ("Failed to fetch"), and from another computer no opened
  picture or clip either, while the gateway wasn't told its public address.
- **A figure leads to the requests it counts.** The hours under Spend, End users, Health, the organizations of a hosted gateway, and for Members and Viewers
  the whole Overview, led to other requests, to too many or to none.
- Invitations and reset links open for whoever gets them. Made on the server itself, at `localhost`, they begin with the gateway's public address, or say that
  they open on this computer only and which setting changes that.
- "Forgot your password?" says how the Owner of a gateway gets back in, with the master key. It sent them to an admin they don't have.
- The second half of a double click could press Block in a key's panel, or answer "Delete files" in the question that asks first.
- A comparison in the Playground stays while one of its results is taken on in Single mode, and the way back leads to it.
- A press on a column's head sorts all of the API keys, not the fifty that show.
- A link to a request of another application opens it, with whose it was. It said "Request log not found".
- Under Spend the Back button closes an open request first.
- The audit log no longer says of a rotated key that its name was taken away, nor of a deactivated account its address.
- Where applications were deleted, Spend says why fewer requests are listed than counted.
- On a phone a finished picture comes into view, and no list has to be pulled aside to reach its buttons.
- A key that may not open a private application's pictures reads why, where it saw torn ones.
- What one types into a list's filters right after Clear or Apply is no longer lost.

[Unreleased]: https://github.com/visgotti/litegen/compare/b18f578...HEAD
