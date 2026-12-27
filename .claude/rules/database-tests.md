---
paths:
  - "litegen-core/src/db/**"
  - "litegen-core/src/management/**"
  - "litegen-core/src/mcp/oauth/**"
  - "litegen-core/migrations/**"
---

# Postgres tests and migrations

## Run the Postgres tests for real

Unless `LITEGEN_PG_TEST_URL` is set, the tests that need Postgres skip
themselves, so a plain `cargo test` never runs any Postgres SQL. Some are in the
library, some in the suites:
`grep -rl LITEGEN_PG_TEST_URL litegen-core/src litegen-core/tests` lists them.

Before you call a Postgres SQL change done, run them against a real database.
`scripts/ci/services.sh` starts a throwaway one in Docker, on a port of its own,
with the Redis and the S3 server that other tests need:

```sh
eval "$(scripts/ci/services.sh up)"
CARGO_INCREMENTAL=0 cargo test --manifest-path litegen-core/Cargo.toml   # with --lib the suites are left out
scripts/ci/services.sh down
```

Two runs at once on one database take each other's rows: a test that claims jobs
and is red then passes by itself.

## Migrations

- sqlx applies every migration the database hasn't seen yet, whatever its
  number. It refuses only when the database has applied a migration that the
  source no longer contains. So a migration that arrives with a lower number
  than ones already applied still runs: 018 (`mcp_oauth`) arrived after 019
  to 022.
- Editing a migration that a database has already applied changes its
  checksum, and litegen then won't start against that database. Migration 018
  (`mcp_oauth`) was edited in place during development. A database that
  applied an older 018 has to be recreated.
