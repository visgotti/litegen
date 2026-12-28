# How LiteGen is built, and running it from source

For whoever changes it. How to send a change in, and which checks it has to pass, is in
[CONTRIBUTING.md](../CONTRIBUTING.md).

## Run it from source

You need:

- **Rust, by [rustup](https://rustup.rs).** `rust-toolchain.toml` names the version, and rustup fetches it by itself.
  Another cargo, Homebrew's for one, ignores that file.
- **Node 22.12 or later**, for the dashboard.
- **On Linux** a C compiler, `pkg-config` and OpenSSL's headers: `apt install build-essential pkg-config libssl-dev`.
- About 4 GB of room on the disk, and 15 GB if you run all of the server's tests.

In the repository's root:

```bash
# Settings: a key for the administrator, one to encrypt vendor keys with
[ -e .env ] || (umask 077; sed -e "s|^LITEGEN__MASTER_KEY=.*|LITEGEN__MASTER_KEY=$(openssl rand -hex 32)|" \
  -e "s|^LITEGEN__SECRETS_KEY=.*|LITEGEN__SECRETS_KEY=$(openssl rand -base64 32)|" .env.example > .env)

# The dashboard: it is made of the SDK and the 3D viewer too
(cd sdks/typescript && npm ci && npm run build)
(cd packages/3d-viewer && npm ci)
(cd dashboard && npm ci && npm run build)

# The server, which finds the dashboard in dashboard/dist and serves it
cargo build --release --manifest-path litegen-core/Cargo.toml
./litegen-core/target/release/litegen
```

`http://localhost:4000` is the dashboard, and the API is at the same address. The database is made in
`data/litegen.db`, and the files go to `data/assets`.

- **For this computer alone, without a key:** `LITEGEN__SERVER__HOST=127.0.0.1`, and no `LITEGEN__MASTER_KEY`.
- **From another folder** name what it finds in this one: `--config <file>`, `LITEGEN_MODELS_DIR` and
  `LITEGEN_DASHBOARD_DIR`.
- **While you change the dashboard,** run its own server beside litegen's, and it shows each change at once:
  [dashboard/README.md](../dashboard/README.md#running-it).
- **While you change the server,** `cargo run --manifest-path litegen-core/Cargo.toml` builds it without optimizing,
  which is quicker.

## The way of a request

```
 your app, the dashboard,                     litegen
 an agent over MCP         ┌───────────────────────────────────────────────┐
        │                  │  who is it, may they, is there room            │
        └─────────────────▶│  → is the request right for the model          │
                           │  → does the budget cover it (held meanwhile)   │      vendors
                           │  → a cached answer?                            │   ┌────────────┐
                           │  → the route: which vendor, which key  ────────┼──▶│ OpenAI,    │
                           │  ← the picture, stored and linked      ◀───────┼───│ fal, …     │
                           │  → charge, log, webhook                        │   └────────────┘
                           └──────┬────────────────┬───────────────┬────────┘
                               database      files (disk, S3)    Redis, with
                          (SQLite, Postgres)                   several servers
```

A video, a 3D model and a picture that takes long are jobs: the request ends once the vendor has taken it, and a loop in
the server (the poller) asks the vendor every five seconds, fetches the result and says so.

`litegen-core` holds two kinds of code. **The engine** turns a request into a result: the vendors' adapters, the
catalog and its prices, the 3D library, storing files. **The server** wraps it for many users: the HTTP API, sign-in,
the database, budgets, hooks, MCP. The server may use the engine, never the other way round, and a test
(`src/engine_boundary_tests.rs`) holds that line.

## Where things are

```
litegen-core/            the server, in Rust
  src/api/               the HTTP API and its OpenAPI document
  src/auth/, access/     permissions, sign-in; who may open a stored file
  src/management/        budgets, limits, end users, settings that change while it runs
  src/mcp/               the MCP server and its sign-in
  src/hooks/             your own code around a call (Python, Node, Bun)
  src/db/                SQLite and Postgres
  src/proxy/             routes, the poller, the cache, webhooks, delivering results
  src/providers/         an adapter for each vendor: image/, video/, model3d/
  src/capabilities/      the catalog: what each model takes, and what it costs
  src/mesh/              reading, writing and converting 3D files: a crate of its own, whose
                         manifest and tests are packages/3d-converter's
  migrations/            the database's steps, for SQLite and for Postgres
  tests/                 the tests that go through the API
.cargo/config.toml       how every cargo command here builds SQLite
models/                  the catalog itself, one YAML file a vendor
dashboard/               the web app (React, Vite)
sdks/                    TypeScript and Python, with what is generated from sdks/openapi.json
packages/3d-converter/   the 3D library for the browser, Node and Python (WebAssembly, a wheel)
packages/3d-viewer/      the 3D viewer the dashboard uses
apps/landing/            the website, litegen.ai
apps/3d-converter/       the converter as a page of its own
scripts/model-drift/     the weekly look at what vendors have changed
scripts/ci/, docs/       CI's jobs on your own machine; what the documents are held to
deploy.js, deploy/       a server at DigitalOcean, set up by script
examples/hooks/          hooks to start from
docs/                    these pages (docs/superpowers/ holds plans and designs of their day)
```

## The tests

```bash
cargo test --manifest-path litegen-core/Cargo.toml --lib <name>                      # those of the library with <name> in their path
cargo test --manifest-path litegen-core/Cargo.toml --test api <suite>::              # one suite that goes through the API
cargo test --manifest-path litegen-core/Cargo.toml --test catalog_conformance        # a program of its own, by its file's name
cargo test --manifest-path packages/3d-converter/Cargo.toml -p litegen-mesh <name>   # the 3D library's
```

`npm run ci -- <job>` runs the dashboard's, an SDK's or the website's, all of them. For less there is the command in that
folder's `package.json`, and `pytest` for the Python SDK. A test that needs Postgres, Redis or S3 skips itself where there is
none ([how to have them](ci.md#running-a-jobs-steps-yourself)).

Where a new one goes:

- **What one function does:** at the end of its own file, in `mod tests`. An adapter's test starts a stand-in for the vendor
  (`wiremock`) and looks at what is sent to it.
- **What a request gets:** a suite in `litegen-core/tests/api/`. A new suite is a file there, and its line `mod <name>;` in the
  `main.rs` beside it. `tests/harness/` makes a whole server with the test models, in memory (`harness::app_with_mock_3d()`),
  and `tests/harness/people.rs` one with people in it, on SQLite and on Postgres.
- **What only the program itself shows,** its start, its settings, its log: `litegen-core/tests/*_e2e.rs`, each a program of its
  own.
- **What the catalog says of a model:** `litegen-core/tests/catalog_conformance.rs`, with the vendor's page that it is from.

## Vendors and models

A model is a row in `models/<vendor>.yaml`: its id, what it takes, what it costs, with the vendor's page each figure is
from. A model of a kind that the vendor's adapter knows needs no code. A new vendor needs an adapter for each kind of
thing it makes (`src/providers/image/openai.rs` is one to read). `.claude/skills/` has the whole list of what a new model or
vendor touches, and which tests it needs: a checklist for whoever adds one.

What the vendors change is looked at once a week: [scripts/model-drift](../scripts/model-drift/README.md).
