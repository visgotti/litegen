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
- **If anybody can sign up on your gateway, give every organization a default budget:** `LITEGEN__DEFAULT_ORG_MAX_BUDGET_USD`, or
  Gateway → Settings on the dashboard. With 0 they use vendor keys of their own or none. Without one they can use yours, as before
  ([what may they spend](docs/hosted.md#before-anybody-can-sign-up-what-may-they-spend)).
- **Look at the keys that were off.** The upgrade tells revoked keys from blocked ones by the audit log, and a revoked one is off for
  good: [list them](docs/upgrading.md#keys-that-were-revoked), and make new ones for those that were only meant to be paused.
- **If you set how long files are kept, and they lie on LiteGen's own disk:** that time holds there now, where 7 days used to be the end
  whatever you had set. See that the disk has the room ([more](docs/upgrading.md#files-on-litegens-own-disk)).
- **If you send `strength` to a Leonardo model,** turn it over: 0.3 is 0.7 now. It means what it does on every other model, near 0 keeps the
  picture and near 1 makes it anew.
- **If you added a model of your own that speaks as OpenAI's videos did, or Google's,** (its `api_base` at another host), it stops working. Sora, Veo on
  the Gemini API and Tencent's old image platform were switched off by their makers in autumn, and LiteGen no longer speaks their protocols.
- **If a program of yours receives the budget alerts,** let it pass over types it doesn't know: more things are told there now.
- **If a script of yours makes pictures over MCP and waits for them,** give `generate_image` a `timeout_seconds`, or let it follow the job:
  after 45 seconds a slow picture comes as a job's id. And a limit that was cleared there by leaving it out has to be sent as `null` now.
- **If something watches `GET /health`,** it is 503 too now while a vendor's account is empty or a model keeps failing. For a load balancer
  there is `/health/ready`.
- **If you copy the SQLite file as a backup,** use `sqlite3 litegen.db ".backup copy.db"` or `scripts/backup-db.sh` instead: while LiteGen
  runs, its database is three files now ([which](docs/RUNBOOK.md#a-sqlite-databases-files)).
- **If your request log is large,** plan about ten seconds of standstill for each million logged requests with SQLite
  ([why](docs/upgrading.md#a-large-request-log-on-sqlite)). On either database you can take out the copies of pictures that earlier versions put
  into it, about a gigabyte for 500 of them ([how](docs/RUNBOOK.md#pictures-in-the-database)).
- **If you keep files in an S3 bucket,** delete what earlier versions left there, once
  ([which files](docs/upgrading.md#leftovers-in-an-s3-bucket)).
- **If you run several servers,** switch TokenHub's and MiniMax's new models off until all of them are new
  ([why](docs/upgrading.md#jobs-in-flight-across-an-upgrade)), and run
  [a few statements](docs/upgrading.md#after-the-last-old-server-has-stopped) once the last old one has stopped.
- **If the settings have `LITEGEN__BACKPRESSURE__MAX_IN_FLIGHT=8`,** take it out. LiteGen fits itself to its machine's memory now, and
  the 8 would refuse the ninth picture that is still being made.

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

- **Refusals have one shape and a code each,** all on one page: [docs/errors.md](docs/errors.md). Some codes have new names.
- An API key on a route for people gets 403 `session_required` (it was a 401).
- A field LiteGen doesn't know is refused by name in every request that changes something. It used to be dropped, a misspelt limit too.
- So is a filter that nothing can match: a status there isn't, a vendor or model LiteGen doesn't have, a key's id that is none. The refusal
  names the values there are, where the answer used to be an empty list.
- A key isn't made with a webhook that is no web address, or an expiry that has passed.
- A vendor that gave no answer in time (`vendor_timeout`) is no longer called `retryable`: it may be making the thing, and billing it.
- A vendor account without credit answers 424 `vendor_rejected`, whatever the vendor calls it, and says that trying again is of no use. A hosted
  gateway's customer no longer reads what the vendor says of the gateway's own account.
- A vendor's 429 comes with its `Retry-After`, and MiniMax's, Hunyuan's and PixVerse's "too many requests" is a 429 too, where it was a 502.
- While the database doesn't answer, requests get 503 `service_unavailable` with a `Retry-After`. It was a 500.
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

For whoever runs it:

- Without a master key LiteGen starts only where nobody else can reach it.
- A backup is made before every deploy, and the deploy stops if it fails.
- The log is one line an event, without colours, once it goes to a file or to Docker, and has a line for each request that was refused or
  failed. A vendor that turns a prompt down is no longer an error there.
- The request log links to a picture's file instead of keeping a copy of its own, so the database grows far slower.
- The price API (`apps/price-api`) is gone. The gateway serves the same prices, at `GET /v1/models`.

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
- `GET /v1/models` finds models by what they can do (`supports`, `task`), says what a second of video costs, and has the fields that OpenAI's
  clients read.
- `GET /v1/auth/key` tells a key its name, organization and what it may do.
- The request log and the spend reports say whose each request was, by name: key, person, end user, tags. Each of them narrows the log, its
  export, the list of generations and the reports.
- Keys show whose they are and when they were last used, and can be found by name, id or the start of the secret.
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
- What is transparent in a picture shows as a checkerboard in its preview, and a finished 3D job shows the picture its vendor drew of it.
- `convert_3d_model` takes a mesh by the generation or the upload it came from.

The dashboard:

- **It comes with the server:** the Docker image and `docker compose up` serve it at the API's own address, and so does a server built from
  source. It works on a phone, and opens with a third of what it used to load.
- **From the first sign-in to the first picture:** the Overview shows the steps, with the first request ready to copy in curl, TypeScript, Python and
  OpenAI's SDK. Each new key comes with that request too, already filled in.
- **The Playground starts with a model that works,** and turns on the free test models where none does yet. It finds others by a few letters, takes
  files from your own machine, opens results large, and saves and links them. Compare runs pictures, clips and 3D models side by side, with what
  each costs. A logged request can be opened there again.
- **Models** shows the ones you can use first, and what a second of video costs.
- **Whose was it, and why did it fail:** Logs has the key, the person and the customer of each request, and finds it by any of them, by its id or to
  the minute. Generations shows the prompts. Overview and Spend draw requests and money over time, and each figure leads to its requests.
- **Keys and budgets at a glance:** each key with its owner, its last use and what it has spent.
- **Audit** says what changed (`max_budget_usd: 5 → 10`), and shows all that one person did, or all that was done to one key.
- **Health** says which vendor's account is empty, which models are left alone and how much failed in the last quarter of an hour.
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
- Any Member could open, delete or build on somebody else's results by their id.
- In the `public` mode, which is the default, the address of a video, a 3D model or a picture on LiteGen's own disk followed from its request's
  id, which more people see than may open the file. A new file's address can't be worked out. For the ones you have:
  [the three modes](docs/storage-access.md#the-three-modes).
- A line of `.env` that couldn't be read dropped the ones after it without a word, the one that keeps files private among them.
- With an organization's own Amazon key, its videos were written to the operator's bucket.
- Vendor keys and links to files could stand in logs and error messages. They don't any more.
- A redirect from a vendor's address to another host was followed, with the key.
- Some vendors repeat the key they refuse, and LiteGen passed that on, in the answer and in its log. If you ever saw one there, replace it.

Money:

- `02880x2880` bought a `2880x2880` picture for a fifth of its price, and a forged clip was priced at one second and billed at thirty.
- A cancelled job's refund could be lost, given twice, or given for a file that was then delivered.
- A job that may have reached its vendor is never sent a second time. Some were made, and billed, twice.
- `lowest_cost`, `lowest_latency` and `weighted_round_robin` do what they say, and a deployment's `rpm_limit` holds.
- Several vendor keys for one vendor lost jobs, which were asked about on another key than the one that had made them.
- A day's spend report leaves out nothing, and a report that lists only some groups says so.
- With the cache on, two different pictures of the same name could be taken for one.
- Luma Ray 3.2 on fal costs what fal charges for it since December ($0.15, $0.30 or $1.20 for 5 seconds), and its clips of 10 seconds, whose
  price fal no longer names, are refused.

Jobs and files:

- One slow download no longer stops LiteGen from asking about every other job, and a vendor's broken answer no longer ends a job that is still
  running.
- A picture whose download fails once is fetched again, or delivered later.
- After a change of LiteGen's address or of a bucket, files kept before are still served, reused and deleted.
- Budget alerts are sent until the receiver takes them, across restarts.
- A job no longer fails because its vendor stops taking the key it began on. It is there once the key is replaced, or the account paid.
- Files on LiteGen's own disk are kept as long as you say. They went after 7 days, each time it started.
- Started on the wrong database, or an empty one, LiteGen no longer deletes the files on its disk.
- What was deleted is gone: second copies in a bucket, prompts in the audit log and in webhooks sent, files of jobs that ended without them.

Speed:

- With SQLite, one long report held up every other request, until some failed with `database is locked`. Reading no longer waits for
  writing, nor writing for reading.
- A picture takes 9 statements at the database instead of 19, and with Postgres each takes one trip instead of two.
- With SQLite, Logs, Overview and Spend are 5 to 20 times as fast on a large log.
- A page of 25 pictures in Generations is some 100 KB instead of 47 MB.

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

[Unreleased]: https://github.com/visgotti/litegen/compare/b18f578...HEAD
