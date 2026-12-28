# Continuous integration

`.github/workflows/ci.yml` runs on every push, to any branch, and on every
pull request. The repository is public, so GitHub's standard runners cost
nothing, and every job runs every time. Require the **`ci-ok`** check in branch
protection: it fails unless every other job passed.

## The jobs

| Job | What it proves |
|---|---|
| `actionlint` | The workflow itself is valid, and its shell steps pass shellcheck. |
| `audit` | No locked dependency has a known vulnerability: both `Cargo.lock` files against the RustSec database (`cargo-audit`), and every `package-lock.json` for a high or critical one in what ships (`npm audit --omit=dev`), the root one whole: its tools deploy, and are handed every production secret. `.github/audit-accepted.json` lists the exceptions, each with its reason. `audit.yml` also runs it by itself each morning on the default branch, since an advisory comes out without a push. |
| `core` | litegen-core: laid out by `cargo fmt`; clippy with `-D warnings`, an `unwrap()` outside a test among them; the lib, every integration suite and the examples, against real Postgres, a real Redis and a real S3 (Zenko CloudServer); the timing tests and the two Redis script-flush tests, run alone; nothing skipped, and no file left behind; the OpenAPI document and both SDKs regenerate unchanged. |
| `release-binary` | `cargo build --release`. The binary goes to the jobs below. |
| `docker` | The image builds, and `.github/scripts/docker-smoke.sh` runs it: with environment variables only and no database setting (the database and kept files in the `/app/data` volume, through a restart and a new container; `docker stop` ends it cleanly), with a mounted config file (as `/app/litegen.yaml`, by `--config`, `LITEGEN_CONFIG_FILE_PATH` or `LITEGEN_CONFIG_FILE`; variables beat it, and nothing the image sets does), as uid 1000, refusing to start with no master key, and on Postgres from the `LITEGEN_DATABASE_*` parts; with the dashboard at the API's address, and the health check that Docker shows. Then the image `deploy.js` ships, which has no dashboard (`--target server`), and that both compose files resolve. A failed check prints its container's log. |
| `dashboard` | Lint, unit tests, build, Storybook build and the stories suite. |
| `dashboard-e2e` | The five Playwright suites against the release binary: `main`, `access`, `hooks`, `multitenant`, and `served`, on the built dashboard as litegen serves it itself. Only a test that fails keeps its video and trace. |
| `landing` | The scripts' tests; the catalog snapshots and the OpenAPI copy match `models/` and `sdks/openapi.json`; `next build`; the built reference page shows every model's exact catalog price, its unit and what it does, each page says of itself what search engines and link previews show, and no link inside the site leads nowhere (`npm run test:built`). |
| `sdk-typescript` | Typecheck, tests, build. |
| `sdk-python` | The tests, integration suite included, on Python 3.10 and 3.14 against the release binary; then the integration suite once more on Postgres, so the statements of both databases run. |
| `viewer` | packages/3d-viewer: typecheck and tests. |
| `converter` | packages/3d-converter: laid out by `cargo fmt`; clippy (native and wasm32), the core tests, the npm package built and tested, the PyPI wheel built, its `.pyi` unchanged, the Python tests on 3.10 and 3.14. |
| `converter-app` | apps/3d-converter against the converter just built: tests, build, e2e and stories. |
| `mcp` | The MCP SDK against the release binary: `/mcp` and `/admin/mcp` smoke tests, a generation, and the OAuth sign-in end to end. |
| `scripts` | model-drift's and mesh-verify's unit tests, with Khronos's schema files fetched and checked, and xmllint installed (`libxml2-utils`) for mesh-verify's Collada schema test; the audit script's; that every Playwright config refuses a `test.only`; `sdks/scripts/fetch-openapi.sh`'s tests (copies of the script against stub gateways and a stub server binary: a failed or bad fetch never replaces `sdks/openapi.json`); that every link in the documents leads somewhere, the tables of models are the catalog's and every variable is explained (`scripts/docs/`), and the runner below (`scripts/ci/`); `deploy.js` and the scripts it sends (`deploy/test/`: every remote command against a fake server, with npm, git, docker, wrangler, SSH and the network faked; the remote scripts run for real under sh and dash against a fake docker), and `scripts/backup-db.sh`. |

## What a red run usually means

- **"generated files are out of date"**: a source moved ahead of its
  generated file. Regenerate and commit what changed:
  - an OpenAPI-visible change (a route, a field, a header, a doc comment the
    OpenAPI shows): `sdks/scripts/regen-all.sh`, then
    `node apps/landing/scripts/sync-openapi.mjs`;
  - a `models/*.yaml` change: `node scripts/docs/providers.mjs` (the tables in the
    README and docs/providers.md) and, after `npm ci` in `apps/landing`,
    `node apps/landing/scripts/sync-capabilities.mjs` and
    `node apps/landing/scripts/sync-models.mjs`;
  - the converter's stub: `packages/3d-converter/python/scripts/build.sh`;
  - `docs/mcp/tools.md` (a Rust test checks it): from `litegen-core/`,
    `cargo run --example mcp_tools_doc > ../docs/mcp/tools.md`.
- **"a test skipped itself"**: a suite that needs a service or a runtime
  (Postgres, Redis, S3, python3, node or bun for the hooks, scripts/mesh-verify's
  packages and xmllint, the litegen binary) passed without running. CI provides all of
  them, so a skip means a job lost one. `.github/scripts/no-skips.sh` lists
  the lines.
- **"the tests left files on this machine"**: they do so on yours too, each time
  they run, until the disk is full. A folder for what a test's server keeps comes
  from `litegen-core/src/util/test_folders.rs` (`harness::a_folder()` in `tests/`)
  and goes when the test ends. One made with `tempfile::tempdir()` goes when it is
  dropped, unless `keep()` was called on it. A `NamedTempFile` is no place for a
  SQLite database: the two files that SQLite puts beside it stay.
- **A test of `scripts/docs/` failed**: it names each link that leads nowhere, each
  heading that code speaks of and that is gone, and each variable without a row in
  [configuration.md](configuration.md#every-variable).
- **`audit` failed**: an advisory was published for something a lock file holds,
  often on a day nobody touched it, so it can fail on any branch. The log names
  the lock file, the package and the fixed version.
  - Raise it: `npm audit fix` in that package's folder (never `--force`, which
    takes major versions), or `cargo update -p <crate>` beside the `Cargo.lock`.
    When the package that pins it has no newer release, `overrides` in
    `package.json` can.
  - If it can't be raised and doesn't matter here, accept it in
    `.github/audit-accepted.json`, with the reason. Take the entry off once
    nothing reports it: the job fails on a leftover one too.
  - To run it yourself: `cargo install --locked cargo-audit`, then
    `node .github/scripts/audit-dependencies.mjs`.
- **`Audit`'s morning run failed on `retired-rows`**: a model's vendor stopped
  serving it yesterday, or earlier. litegen stopped offering it by itself; take
  the row out as the job's message says (`node scripts/model-drift/retired.mjs`
  prints it). It runs by itself, never on a push: no branch goes red on a
  vendor's date.
- **Layout**: `cargo fmt` in `litegen-core/`, and `cargo fmt --all` in
  `packages/3d-converter/`, lay the code out. The width is in `rustfmt.toml`, which
  editors heed too.
- **Clippy**: CI uses the toolchain `rust-toolchain.toml` pins (1.99.1).
  Locally, put rustup's proxies first on `PATH` (see
  `.claude/rules/working-in-this-repo.md`).

## Running a job's steps yourself

```sh
npm run check                 # the Node jobs, side by side: lint, types, unit tests, builds
npm run check -- --rust       # and the layout, clippy and the tests of the server and of the 3D library, in your own target folders
npm run ci                    # which jobs there are
npm run ci -- landing         # one of them
npm run ci -- dashboard-e2e --matrix suite=access --binary litegen-core/target/debug/litegen
```

`npm run ci` reads the job's steps from `ci.yml` and runs them as GitHub would, on a clean
copy of your tree: what git tracks and what it would add. So it finds the file you forgot to
add, and leaves your own `node_modules` alone. The tools are your own (Node, Rust, Python,
Docker). What only makes sense on GitHub's machine is left out, and named. Jobs that need the
server take the one `npm run ci -- release-binary` made, or any other with `--binary`.
`scripts/ci/run-job.mjs` begins with all it can do.

The `core` job needs Postgres, Redis and S3, and `sdk-python` Postgres. `scripts/ci/services.sh up`
starts them in Docker, on ports of their own, and the runner takes those alone, never a
database of yours that listens where GitHub's would. For your own shell:

```sh
eval "$(scripts/ci/services.sh up)"     # and `scripts/ci/services.sh down` when you are done
```

Without them the tests that need one skip themselves. They write into the databases and empty
them (some run `SCRIPT FLUSH` on the Redis), so never name one that serves anything.

The Playwright suites take `LITEGEN_E2E_BINARY` (any litegen build), with
`LITEGEN_E2E_MODELS` for the `models/` folder of a build that isn't this
tree's, and run faster with `LITEGEN_E2E_FAST=1` (no slow motion, no videos).
The Python SDK's integration tests boot `litegen-core/target/debug/litegen`.
Each takes a build that is there: `cargo build --manifest-path litegen-core/Cargo.toml`.

## Publishing a version

A version tag publishes the Docker image (`.github/workflows/release.yml`):

1. Set the version in `litegen-core/Cargo.toml`, and move what `CHANGELOG.md`
   has under "Unreleased" under it. Push, and wait for `ci-ok`.
2. `git tag v1.2.3 && git push origin v1.2.3`. The tag has to name the version
   of `Cargo.toml`. A trial is `v1.2.3-rc.1`: it gets that one name.
3. The workflow builds the image for amd64 and arm64, runs the same checks on
   each as CI, and pushes `ghcr.io/<owner>/litegen` as `1.2.3`, `1.2` and
   `latest`. Nothing is named until both have passed.
4. The first time only: make the package public on GitHub (Packages, litegen,
   Package settings).

## What CI leaves out, and why

- **Live vendor tests** (the `#[ignore]`d `live_*` suites, `dashboard/e2e-live`):
  they need paid keys, and a pull request from a fork gets no secrets.
- **The weekly model-drift run** (`scripts/model-drift/check.mjs`): it fetches
  vendor pages, so it checks the vendors, not this code. Its unit tests run.
- **mesh-verify's render matrix**: it needs Blender and assimp. Its unit tests
  run.
- **Lint for the landing page**: it has no ESLint config; `next build`
  type-checks it.

## Updates

`.github/dependabot.yml` proposes them, and the pull request's CI run checks
them: the actions, which are pinned to commit SHAs, each week; the crates and
the npm packages each month, one pull request each, minor and patch versions
only. It says which are left out, and why. The `audit` job says when a package
has to move at once, because of a known vulnerability.
