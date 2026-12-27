# LiteGen SDKs

First-party SDKs for the LiteGen HTTP API — image, video and 3D generation.
Types and low-level clients are generated from the OpenAPI spec served by
`litegen-core` at `/openapi.json`; the ergonomic `LiteGenClient` facade is
hand-written on top of that.

For AI agents and MCP clients (Claude Code, ChatGPT, Codex, Cursor and
others), LiteGen also serves the same API as an MCP server: see
[docs/mcp](../docs/mcp/README.md).

## Packages

Neither is on npm or PyPI yet: each README says how to install it from this
repository. (`litegen` on PyPI is somebody else's.)

- [`typescript/`](./typescript) — `@litegen/sdk`. Universal (Node 18+,
  browsers, Deno, Bun). Native `fetch`. ESM + CJS build via `tsup`. Request and
  response types come straight from the generated `schema.d.ts`.
- [`python/`](./python) — `litegen-sdk`, imported as `litegen`. Python
  3.10+. Sync and async clients on top of `httpx`, returning plain dicts typed
  by the TypedDicts in `litegen.types`, which are generated from the spec too
  ([`scripts/python-types.py`](./scripts/python-types.py)). The async client is
  written by hand and the sync one, `client.py`, is generated from it
  ([`scripts/python-sync-client.py`](./scripts/python-sync-client.py)), so a new
  method is written once. `litegen._generated` holds the attrs models
  `openapi-python-client` emits. The clients use none of them: the integration
  tests do, and `litegen` loads one only when somebody asks for it by name.

Both cover the async families the same way: `videos.generate` and
`models3d.generate` return a job that can be awaited for the final state or
iterated for progress, and report params lax mode (`strict: false`) dropped.
They send again what fails for the moment by the same rules
([`waits.ts`](./typescript/src/waits.ts), [`_waits.py`](./python/litegen/_waits.py)):
change one, change the other.

## Regenerating from `litegen-core`

```bash
cargo build --manifest-path litegen-core/Cargo.toml   # the script boots this debug binary
./sdks/scripts/regen-all.sh
```

The script:
1. Boots `litegen-core` (or uses `LITEGEN_BASE_URL` if already running).
2. Curls `/openapi.json` into `sdks/openapi.json`.
3. Runs `openapi-typescript` for the TS SDK.
4. Runs `openapi-python-client` for the Python SDK — pinned to the release that
   produced the committed output (see the comment in `regen-all.sh`), so a
   regeneration diff is a schema change and nothing else. It can't send a
   form, so it reads each route's JSON body only, and no route that takes
   nothing but a form (`scripts/python-codegen-spec.py`).
5. Writes the Python types from the spec (`litegen/_schemas.py`), and the
   Python sync client from the async one.

CI fails if `git diff sdks/` is non-empty after running this script — the
canonical source of truth for types is `litegen-core`, and the SDKs must
keep up. The landing site's copy (`apps/landing/public/openapi.json`) is
refreshed from `sdks/openapi.json` by its `sync-openapi` build step.

## Contract tests

`typescript/test/contract.test.ts` and `python/tests/test_contract.py` fail
when a spec operation has no SDK method, or the SDK calls a path the spec does
not declare. `python/tests/test_types_contract.py` fails when a Python method is
annotated with another answer than the spec gives its route, and, with the type
check of `typescript/test/filters.test.ts`, when a list doesn't take a filter
that the spec has for it. Known gaps are ratcheted in
[`contract-allowlist.json`](./contract-allowlist.json): shrink it as methods
land, never grow it to silence new drift.

## Development

Each package has its own README and test/build scripts. Both ship example
scripts under `examples/` (`generate-3d.ts` / `generate_3d.py` for 3D).
