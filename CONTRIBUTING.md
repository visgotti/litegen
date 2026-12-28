# Contributing

Thank you for looking. A question, a fault or an idea goes into an
[issue](https://github.com/visgotti/litegen/issues); a change into a pull request.

## First build and first run

[docs/development.md](docs/development.md#run-it-from-source) says what to install and how to build and start it, and
[the rest of that page](docs/development.md#the-way-of-a-request) where everything is.

## Before you push

```bash
npm run check                  # what CI asks of the Node parts: lint, types, tests and builds. A few minutes
npm run check -- --rust        # and of the Rust ones: the layout, clippy and the tests of the server and of the 3D library
npm run ci -- <job>            # any one job of .github/workflows/ci.yml, its own steps on a clean copy
```

Each reads its commands from `ci.yml`, so it runs what CI will. The server's tests skip what needs Postgres, Redis or S3,
unless `scripts/ci/services.sh up` has started them (Docker). [docs/ci.md](docs/ci.md) lists the jobs, and what a red one
usually means.

- **A test comes with a change:** one that fails without it. For a fault, write the test first and see it fail.
  [How to run one, and where a new one goes](docs/development.md#the-tests).
- **No live vendor calls in tests.** The `live_*` suites are for somebody with keys, by hand, and cost money. Everything else runs
  against stand-ins, or the mock models.

## What to write anew, after what

CI fails when one of these is out of step with its source, and says which.

| After a change to | Run |
|---|---|
| a route, a field, or a comment that the API's document shows | `sdks/scripts/regen-all.sh`, then `node apps/landing/scripts/sync-openapi.mjs` |
| an MCP tool, or such a comment | in `litegen-core/`: `cargo run --example mcp_tools_doc > ../docs/mcp/tools.md` |
| `models/*.yaml` | `node scripts/docs/providers.mjs`, and in `apps/landing/`, after `npm ci` there: `npm run sync-models && npm run sync-capabilities` |
| the Python SDK's `async_client.py` | `python3 sdks/scripts/python-sync-client.py` |

And by hand:

- **A change that somebody notices** gets a line in [CHANGELOG.md](CHANGELOG.md), under Unreleased. One that asks something of whoever
  runs a server goes under "Do this when you upgrade".
- **A new setting** gets a row in [docs/configuration.md](docs/configuration.md#every-variable), **a new error code** one in
  [docs/errors.md](docs/errors.md). Tests hold both to it.
- **A document** says a thing in one place, in plain words, for somebody who has never seen the code. A test follows every link.

## The database

A change to the tables is a new file in both `litegen-core/migrations/sqlite/` and `litegen-core/migrations/postgres/`, with the
next number. **Never change one that has been in a version:** LiteGen would refuse to start on every database that has run it. Think of a
table with a million rows, which people read and write while it runs, and say in [docs/upgrading.md](docs/upgrading.md) what a
large one takes.

## Lines that tests hold

- **The engine doesn't know the server.** `providers/`, `capabilities/`, `mesh/` and the others that turn a request into a result
  never use the API, the database or the settings ([why, and the lists](.claude/rules/engine-boundary.md)). `mesh/` stands wholly alone
  ([its rules](.claude/rules/mesh-standalone.md)).
- **The SDKs and the dashboard hold no rule of the server's.** What a client needs to know, the API says.
- **Rust** is laid out by `cargo fmt` (`cargo fmt --all` in `packages/3d-converter`), passes clippy with `-D warnings`, and has no
  `unwrap()` outside a test.

A new model or vendor has a list of its own of what it touches:
[development.md](docs/development.md#vendors-and-models).
