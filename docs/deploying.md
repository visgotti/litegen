# Running LiteGen

LiteGen is one program with a database and a place for files. This page compares the ways
to run it and has what every one of them needs before others use it: an address over HTTPS,
a backup, a health check. Settings are on [their own page](configuration.md), and so is
[changing to a new version](upgrading.md).

## The ways compared

| | [One container](#one-container) | [Compose](#compose) | [A droplet, by script](#a-droplet-by-script) | [Several servers](#several-servers) |
|---|---|---|---|---|
| For | trying it, one person | a team, on one server | a server at DigitalOcean, set up from your own machine | more than one server can do, or a server that may fail |
| Needs | Docker | Docker with Compose 2.24.4 or later; for HTTPS a domain | Node, a DigitalOcean account, a registry for the image | Postgres, S3 or the like, Redis, a load balancer |
| Database | SQLite, in the volume | Postgres, beside it | Postgres, beside it | your Postgres |
| Files | in the volume | in a volume | in a volume, or S3 | S3 |
| HTTPS | none of its own | [two lines in `.env`](#https) | Caddy, set up for you | your load balancer's |
| New version | build, then the same volume | `git pull`, `docker compose up -d --build` | `node deploy.js proxy` | one after the other |
| Memory at rest | about 50 MB | about 115 MB, and 40 MB for Postgres | | |

[From source](development.md#run-it-from-source) works too, without Docker. There is no image to
download yet: the first start builds one, which compiles the server. That takes a few minutes on a
fast computer and up to half an hour on a small server; later builds reuse most of it.

**A build takes far more memory than LiteGen itself:** 4.6 GB with four processors or more, 4.2 GB with
one. A server with less needs swap for it, once:

```bash
sudo fallocate -l 4G /swapfile && sudo chmod 600 /swapfile && sudo mkswap /swapfile && sudo swapon /swapfile
```

Or build it on another computer, with the same kind of processor, and bring it over:
`docker save litegen | ssh you@your-server docker load`. Where [`deploy.js`](#a-droplet-by-script) builds on the
droplet, it sees to 4 GB of swap by itself.

## Compose

`docker-compose.yml` runs LiteGen, with its dashboard, and Postgres. Every setting comes from a file
`.env` beside it, which git ignores:

```bash
git clone https://github.com/visgotti/litegen.git && cd litegen
[ -e .env ] || (umask 077; sed -e "s|^LITEGEN__MASTER_KEY=.*|LITEGEN__MASTER_KEY=$(openssl rand -hex 32)|" \
  -e "s|^LITEGEN__SECRETS_KEY=.*|LITEGEN__SECRETS_KEY=$(openssl rand -base64 32)|" .env.example > .env)
docker compose up -d
```

`http://localhost:4000` is the dashboard, and the API is at the same address. `docker compose logs litegen`
says how the start went. Gone through once more, the commands leave a `.env` that is there as it is.

- **Settings:** any variable of [configuration.md](configuration.md#every-variable) may stand in `.env`,
  a vendor's key among them. After a change: `docker compose up -d`.
- **A config file** instead, or as well, for what has no variable (model routes, hooks): copy
  `litegen.example.yaml` to `litegen.yaml`, fill it in, and take the `#` away from the
  `./litegen.yaml:/app/litegen.yaml:ro` line in `docker-compose.yml`. A variable beats the same setting
  in the file.
- **Another port:** `LITEGEN_PORT=8080` in `.env`. (`LITEGEN__SERVER__HOST` and `LITEGEN__SERVER__PORT` are the ones inside
  the container, which the stack sets itself.)
- **A Postgres of your own:** `LITEGEN_DATABASE_URL=postgres://…` in `.env` ([Postgres](scaling.md#database-postgres)). The one
  beside LiteGen starts all the same, and stays empty.
- **It deletes each picture, clip and 3D model after 7 days.** For another time, or none, set *Delete after* on the dashboard's
  Organization page (0 keeps them), or give it a bucket ([how long files are kept](storage-access.md#retention-and-deleting)).
- **Keep `.env` safe.** Without its `LITEGEN__SECRETS_KEY` nobody can read the vendor keys you save on the
  dashboard, in a backup either.

### HTTPS

On a server with a domain whose DNS record points at it, and with ports 80 and 443 open to the world, put two
lines into `.env`:

```bash
LITEGEN_DOMAIN=litegen.example.com
COMPOSE_FILE=docker-compose.yml:docker-compose.https.yml
```

`docker compose up -d` then starts Caddy too. It gets a certificate by itself, renews it, and passes
everything on to LiteGen, whose links now begin with `https://litegen.example.com`. Port 4000 is only there
for the server itself.

## One container

SQLite and the files LiteGen keeps go into one volume, and the settings come from a file `.env`, as with Compose:

```bash
git clone https://github.com/visgotti/litegen.git && cd litegen
[ -e .env ] || (umask 077; sed -e "s|^LITEGEN__MASTER_KEY=.*|LITEGEN__MASTER_KEY=$(openssl rand -hex 32)|" \
  -e "s|^LITEGEN__SECRETS_KEY=.*|LITEGEN__SECRETS_KEY=$(openssl rand -base64 32)|" .env.example > .env)
docker build -t litegen .
docker run -d --name litegen --restart unless-stopped -p 4000:4000 -v litegen-data:/app/data --env-file .env litegen
```

Keep `.env`: every later container needs the same keys. A changed line of it counts once the container is made anew (`docker rm -f litegen`, then
`docker run …` again). Docker takes each line as it stands, so without quotes.

Settings may come from a config file too, or from both. A variable beats the file:

```bash
# A config file, read as /app/litegen.yaml
docker run -d --name litegen -p 4000:4000 -v litegen-data:/app/data \
  -v "$PWD/litegen.yaml:/app/litegen.yaml:ro" litegen

# One anywhere else, named by --config (or LITEGEN_CONFIG_FILE_PATH)
docker run -d --name litegen -p 4000:4000 -v litegen-data:/app/data \
  -v "$PWD/conf:/config:ro" litegen --config /config/litegen.yaml
```

- **No vendor's key yet?** The line `LITEGEN__PROVIDERS__MOCK__API_KEY=` in `.env` turns on models that need none and cost nothing, such as
  `mock/visual-image-gen`. Take it out for real use.
- **`/app/data` holds everything it keeps:** the database (`/app/data/litegen.db`) and the files
  (`/app/data/assets`). Without a named volume, a new container starts empty.
- **It deletes each of those files after 7 days,** unless you set another time or give it a bucket
  ([how long files are kept](storage-access.md#retention-and-deleting)).
- It runs as user 1000, so a folder of your own mounted there must be writable by that user.
- Without a master key it refuses to start ([why](#before-others-can-reach-it)).
- For Postgres, set `LITEGEN_DATABASE_URL`, or its parts ([Postgres](scaling.md#database-postgres)). One that you run in Docker
  yourself needs `--shm-size=256m`: Docker gives it 64 MB of shared memory, a report by tag over a large log takes 13 MB
  of them, and once there are none left the report answers 500. The compose files here have it already.
- The image has no Python, Node or Bun. For [hooks](hooks.md#deploying), build on it with what they need.
- `docker stop` ends it in order: it finishes what it is doing first.
- `docker build --target server -t litegen .` leaves the dashboard out, for a server where another program
  serves it.

## A droplet, by script

`deploy.js` sets up a server at DigitalOcean and keeps it up to date, from your own machine: LiteGen and Postgres in
containers, Caddy in front with a certificate, the dashboard at your domain with the API under `/api`. It is how
litegen.ai is run. It builds the image on your machine and passes it through GitHub's registry, or builds it on the
droplet itself.

```bash
npm ci
cp -n .env.deploy.template .env.deploy  # and fill it in: the file explains each line
node deploy.js provision                # makes the droplet, or finds it again
node deploy.js proxy                    # LiteGen and Postgres
node deploy.js web                      # the dashboard and the website
```

`--dry-run` with any of them says what it would do and sends nothing. A second instance has a file and a name of its
own (`--deploy-env .env.deploy.<name>`). Each `proxy` run saves the database first and stops if it can't
([backups](#backups)), and [the runbook](RUNBOOK.md#rolling-a-deploy-back) has the way back from a version that
doesn't work.

## Several servers

One LiteGen serves hundreds of requests at once, since most only wait for a vendor. For more, or to have a second one
when the first fails, run several behind a load balancer. They need a Postgres that all of them reach, S3 for the
files, and a Redis for what they count together. [scaling.md](scaling.md) has the settings and what is shared.

## Before others can reach it

- **A master key.** On a single-tenant server a request without a key may do everything, which is meant for your own
  machine. So LiteGen refuses to start without `LITEGEN__MASTER_KEY` where others could reach it: when it listens on
  another address than loopback (it listens on all unless told otherwise), or has a
  `LITEGEN__SERVER__PUBLIC_BASE_URL` that isn't loopback, since a proxy then sends it strangers.
  `LITEGEN__ALLOW_NO_AUTH=true` turns that off, for a network you trust or behind a proxy that asks for a sign-in
  itself. Such a server has to know the address people use, below: it answers to no name it doesn't know
  ([why](configuration.md#how-values-are-read)). A server in [hosted mode](hosted.md) always asks for a key.
- **The Owner's account.** Whoever signs up first gets it: do it yourself, or name the only address that may
  (`LITEGEN__OWNER_EMAIL`, [accounts](accounts.md#the-first-account)).
- **The address people use**, `LITEGEN__SERVER__PUBLIC_BASE_URL`. Links to files, invitations and the MCP addresses
  begin with it. Compose with [HTTPS](#https) sets it from the domain.
- **HTTPS.** Browsers don't keep a sign-in over plain HTTP, except on your own computer
  ([the exception for a network you trust](configuration.md#signing-in-over-plain-http)).
- **What may be spent.** Give [keys and the organization](management-api.md#limits-and-budgets) a budget. Before
  anybody can sign up, read [what they may spend](hosted.md#before-anybody-can-sign-up-what-may-they-spend).
- **[A backup](#backups)**, and a copy of the secrets key somewhere else.
- **An address for alerts:** Gateway → Settings takes the URL of a Slack or Discord webhook, and LiteGen says there when a vendor's
  account is empty, a budget is reached or its store is full ([alerts](management-api.md#alerts)).

## Behind your own proxy

LiteGen doesn't speak HTTPS itself. Put it behind Caddy, nginx, Traefik or a load balancer, and keep its own port
closed to the outside. A `Caddyfile` for it is two lines:

```caddyfile
litegen.example.com {
    reverse_proxy litegen:4000
}
```

What the proxy has to do:

- **Set `LITEGEN__SERVER__PUBLIC_BASE_URL`** to the address outside. Without it MCP answers `403 Forbidden: Host header
  is not allowed`, and links to files say `http://127.0.0.1:4000`.
- **Pass the `Host` header on**, and the visitor's address in `X-Forwarded-For`: sign-ins are limited by it.
- **Send answers on as they come** (no buffering), and allow large bodies and long requests.

Caddy does the last two by itself. nginx needs a few lines: [the whole example, with sizes and times](mcp/self-hosting.md#behind-a-reverse-proxy).

### Web pages on another domain

The dashboard needs nothing: it is at the API's own address. For a web page of yours that calls LiteGen from the browser,
name its address, or the browser refuses the answer:

```bash
LITEGEN_CORS_ORIGINS=https://app.example.com,https://admin.example.com
```

## Health checks

| Address | |
|---|---|
| `GET /health/live` | The process runs: `200 {"status":"ok"}`. For a container's liveness probe. |
| `GET /health/ready` | It can work: `200` when the database answers, `503` with `not_ready` when it doesn't, or when it is a Postgres that takes no writes just now, and with `stopping` once it was told to stop. For a load balancer or a readiness probe. The providers it lists are for information. |
| `GET /health` | The vendors, for you: it shows each vendor the gateway's own key, and on a single-tenant server the one saved under Providers ([what it asks](provider-config.md#checking-a-key)) and is `503` when one is in trouble. It takes the master key (on a single-tenant server a key with `read` will do). Never give it to a load balancer: one vendor's bad day would take every server out. |

The image and the compose file have a health check already. What else a running server says of itself:
[monitoring.md](monitoring.md).

## Backups

A backup is two things: **the database** (accounts, keys, budgets, vendor keys, the log) and **the files** LiteGen keeps
(pictures, videos, 3D models), unless those are in a bucket. Keep a third thing apart from both: `.env`, for its
`LITEGEN__SECRETS_KEY`. Without it nobody can read the vendor keys in a backup.

A backup may be made while LiteGen runs. It is put back **into an empty database, before LiteGen starts on it**.

### With compose

In the folder of `docker-compose.yml`:

```bash
mkdir -p backups && chmod 700 backups
docker compose exec -T db pg_dump -U litegen -Fc litegen > backups/litegen.dump
docker compose exec -T litegen tar -cz -C /app/data assets > backups/litegen-files.tgz
```

And back, on a new server or after `docker compose down -v`, which deletes everything (`.env` first, from its copy):

```bash
docker compose up -d --wait db
docker compose exec -T db pg_restore -U litegen -d litegen --no-owner --exit-on-error < backups/litegen.dump
docker compose up -d --wait
docker compose exec -T litegen tar -xz -C /app/data < backups/litegen-files.tgz
```

Every night at three, the last two weeks kept (`crontab -e`; in a crontab a `%` needs the `\`):

```
0 3 * * * cd /path/to/litegen && docker compose exec -T db pg_dump -U litegen -Fc litegen > backups/part && mv backups/part backups/litegen-$(date +\%F).dump && find backups -name 'litegen-*.dump' -mtime +14 -delete
```

### With one container

```bash
docker exec litegen sqlite3 /app/data/litegen.db ".backup /app/data/backup.db"
docker cp litegen:/app/data/backup.db ./litegen.db
docker exec litegen tar -cz -C /app/data assets > litegen-files.tgz
```

And back:

```bash
docker stop litegen
docker run --rm -v litegen-data:/app/data -v "$PWD:/from:ro" --entrypoint sh litegen \
  -c 'rm -f /app/data/litegen.db-wal /app/data/litegen.db-shm && cp /from/litegen.db /app/data/litegen.db && tar -xz -C /app/data < /from/litegen-files.tgz'
docker start litegen
```

### With deploy.js

The server saves its database before every deploy and every night at three, into `/opt/litegen/backups` (on a shared host
`/opt/<stack>/backups`), and keeps the ten newest of each: `litegen-<time>.dump` and `nightly-<time>.dump`. One that fails
leaves no file, and `journalctl -t litegen-backup` (`<stack>-backup`) says why. `LITEGEN_NIGHTLY_BACKUP=off` in the deploy's settings file
turns the nightly one off. [Putting one back](RUNBOOK.md#rolling-a-deploy-back).

### Your own database

`scripts/backup-db.sh` saves whatever database LiteGen's variables name, SQLite or Postgres, into a folder, as a file that
only you can read:

```bash
LITEGEN_DATABASE_URL=postgres://user:pass@localhost/litegen ./scripts/backup-db.sh /var/backups/litegen
LITEGEN_DATABASE_URL=sqlite://data/litegen.db ./scripts/backup-db.sh /var/backups/litegen
```

It needs `pg_dump` or `sqlite3` on that machine. A Postgres copy goes back with
`gunzip -c <file>.sql.gz | psql -v ON_ERROR_STOP=1 <url of an empty database>`, a SQLite one by putting it where the
database was, with LiteGen stopped ([its three files](RUNBOOK.md#a-sqlite-databases-files)).

### On another machine

A backup on the server it is of is gone with the server. Fetch them from elsewhere, every day:

```bash
rsync -a --ignore-existing server:/path/to/litegen/backups/ ./litegen-backups/
```
