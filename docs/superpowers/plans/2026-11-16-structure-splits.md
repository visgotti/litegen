# Large-file splits: implementation plan (plan 1 of 2)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Split `api/handlers/mod.rs`, `proxy/router.rs`, `proxy/poller.rs`, `db/sqlite.rs`, `db/postgres.rs` and `db/trait_def.rs` into domain modules. Each step is a pure move, proven identical by the characterization checks, and each step is its own commit.

**Architecture:**
- Children import their parent with `use super::*`.
- Parents keep their `use` blocks and re-export each child (`pub use child::*`), so every external path, `api/openapi.rs`'s `paths(...)`, and every test path stays the same.
- `DatabaseStore` becomes a supertrait over ten domain sub-traits, with method bodies moved verbatim.
- Plan 2, the account-layer redesign, starts only after this plan's phase D. It targets `db/traits/accounts.rs` and `db/{sqlite,postgres}/accounts.rs`.

**Tech stack:** Rust 1.99.1 (pinned), axum, utoipa, sqlx 0.8.6, async-trait.

**Spec:** `docs/superpowers/specs/2026-11-16-accounts-and-structure-design.md` §5.

**Companion, required reading for every task:** `.superpowers/sdd/2026-11-16-refactor/split-plan.md`, with line maps at `6cbdba3`. Its sections:
- §2: the move recipe;
- §3: file by file, with the exact items per new file;
- §4: the move order;
- §5: the checks C1–C11;
- appendices A and D: line ranges.

This plan gives the decisions and the order. The companion gives the line ranges.

## Global constraints

- **Pure moves only.** Allowed edits: `mod` and `use` lines; the visibility of an item used across the new boundary, raised exactly to the nearest common ancestor; re-anchoring a `super::` path as `crate::…`; boundary-list entries; de-indenting an extracted test module by 4 spaces. **Not allowed:** renames, reordering inside an item, comment edits, rustfmt, or any change to logic (split-plan §2).
- **Test module names stay.** CI's `TIMING_TESTS` (`.github/workflows/ci.yml`) matches bare fn names.
- **Untouched:** `api/handlers/convert.rs`, `store/mod.rs` and `mesh/`. `packages/3d-converter/core/tests/handler_tripwire.rs` hashes items in the first two.
- **Cargo:** only through `zsh .superpowers/sdd/2026-11-14-leftovers-fix/cargo-turn.sh <tag> <cargo args>`, from `litegen-core/`. Exit 75 means you didn't get a turn: run it again. Never run two at once. Use `CARGO_INCREMENTAL=0` for the whole run.
- **Toolchain:** `PATH=/opt/homebrew/opt/rustup/bin:/opt/homebrew/bin:/usr/local/bin:$PATH`. `cargo clippy --version` must print 0.1.99.
- **Shared tree:**
  - Before a step, `git status --short -- <its files>` must be empty.
  - Never leave anything staged.
  - Never `git add -A` or `git commit -a`.
- **Commits** (the user approved one per verified step, with the push at the end of plan 2):
  - Make each commit in one command: `git add <new paths> && git commit -q -m "<msg>" -- <old paths> <new paths>`.
  - Messages look like `refactor(handlers): move the key routes into handlers/keys.rs`.
  - No `Co-Authored-By` and no "Generated with" lines. The author is the repo's configured `visgotti`.
- **No mutation testing**: no planted bugs and no "negative controls". A new guard test is shown to pass at the baseline, with a note of the regression it would catch.
- **Disk:** if free disk drops below 20 GiB (`df -g /`), stop and report. Cleanups need the user's yes.
- **Ledger:** add a line per step to `.superpowers/sdd/2026-11-16-refactor/ledger.md`: the time (from `date`), the step, the commit hash and the check results.

## Review focus

These are the failure modes a pure move can still hit. The checks catch each of them, and each reviewer confirms them.
1. **A utoipa operation dropping out of the spec.** That happens if a re-export misses the generated `__path_X` struct. C1 must be byte-identical, and C7 must pass.
2. **A test silently lost or renamed.** C3's count per binary and its exact name list after the step's declared renames. Any `TIMING_TESTS` name must still exist.
3. **A glob import resolving to a different item.** It would be a compile error under `-D warnings` (`ambiguous_glob_reexports`), never silent. The reviewer checks that no `#[allow]` was added to quiet one.
4. **`include_str!`, `include_bytes!` or `#[path]` breaking after a file moves.** These are relative to the file. split-plan §3 lists them per file. A wrong path is a compile error, but a fixture swapped for another file of the same name isn't, so the reviewer checks each one.
5. **A step that edits behaviour.** C8's move residue must contain only the allowed line kinds.

---

### Task 1: The harness, the baseline and the route-inventory test (phase 0)

**Files:**
- Create: `litegen-core/tests/route_inventory_api.rs`, the permanent test C7, using `tests/harness` the way other integration tests do.
- Create, uncommitted (git-ignored): `.superpowers/sdd/2026-11-16-refactor/bin/{services.sh,check.sh,c1-openapi.sh,c3-inventory.py,c6-routes.py,c8-residue.py}` and `.superpowers/sdd/2026-11-16-refactor/baseline/`.

**Interfaces:**
- Produces `bin/check.sh <step-tag> [--routes] [--full]`. It runs C1, C2, C3, C4, C5 and C8 for the step, plus C6 with `--routes` and C10 with `--full`. It writes `baseline/../steps/<step-tag>/` and exits non-zero on the first difference, naming it.
- Produces `bin/services.sh`, which starts or reuses three services and prints their `export` lines for `LITEGEN_PG_TEST_URL`, `LITEGEN_REDIS_TEST_URL` and `LITEGEN_S3_TEST_*`:
  - Postgres 16 on 127.0.0.1:55461;
  - Redis on 56401;
  - the zenko CloudServer on 58001, with `accessKey1`/`verySecretKey1`.

  It picks ports that don't collide with the gate's 55451 and 56391.

- [ ] **Step 1: Write C7.** `every_documented_operation_is_routed`:
  - Build the app with the harness's default config.
  - For each (path, method) in `litegen::api::openapi::ApiDoc::openapi().paths`, send a request without a credential through `tower::ServiceExt::oneshot`. Path params get dummies (`{x}` becomes `x0`, and `{*x}` becomes `a/b`), and POST, PUT and PATCH carry a `{}` JSON body.
  - Assert, for each operation: `status != 405`, and `!(status == 404 && body.is_empty())`. axum answers an unmatched route with an empty-bodied 404, and the router sets no fallback.
  - Collect every failing `(method, path, status)` and assert the list is empty, so one run names them all.
- [ ] **Step 2: Run it and see it pass at the baseline.**
  - Run: `cargo-turn.sh t1 test --locked --test route_inventory_api`.
  - Expected: `1 passed`.
  - Record in the ledger what it guards: a documented route dropped from the router, or mounted under a different method.
- [ ] **Step 3: Write the scripts as split-plan §5 specifies C1, C3, C6 and C8**, plus `services.sh` and `check.sh` as above.
  - C1 boots the binary the way `sdks/scripts/fetch-openapi.sh` does, on a free port with a temporary config. It never writes into `sdks/`.
  - C6 runs twice at the baseline and drops any row that differs between those runs.
- [ ] **Step 4: Take the baseline.**
  - Run: `bin/check.sh baseline --routes --full`.
  - Expected:
    - C1 is equal to `sdks/openapi.json`;
    - C2 is current, with the MCP test counts at 123/26;
    - C3, C6 and C10 write their reference files;
    - C10's per-binary `test result:` totals are recorded.
- [ ] **Step 5: Commit C7.** `git add litegen-core/tests/route_inventory_api.rs && git commit -q -m "test: every documented operation is routed" -- litegen-core/tests/route_inventory_api.rs`. Then re-take the C3 baseline: `bin/check.sh baseline-c7`.

### Task 2: `proxy/router.rs` becomes `proxy/router/` (phase R)

**Files:** `litegen-core/src/proxy/router.rs`, `router_tests.rs` and the new `proxy/router/{mod.rs,router_tests.rs,error.rs,rehost.rs,image.rs,video.rs,model3d.rs}` with the six test-module files (split-plan §3.2). Also `litegen-core/src/engine_boundary_tests.rs`, where `SERVER_PROXY_FILES` replaces `"router.rs"` and `"router_tests.rs"` with `"router/"`.

**Interfaces:** every `crate::proxy::router::…` path stays valid through `pub use` in `router/mod.rs`.

- [ ] **Step 1: R1, the rename.** Rename to `router/mod.rs` and `router/router_tests.rs`, drop `#[path = "router_tests.rs"]`, and update the boundary list.
  - Run: `bin/check.sh R1 --routes`.
  - Expected: all checks equal, and C5 *runs* `every_proxy_file_is_classified` and passes.
  - Commit: `refactor(router): make proxy/router a folder`.
- [ ] **Steps 2–7: R2 to R7 (split-plan §4), one commit each.** R2 is the six inline test modules as files. R3 is `error.rs`, R4 `rehost.rs`, R5 `image.rs` (with the `super::segmentation` re-anchor), R6 `video.rs` and R7 `model3d.rs`.
  - After each: `bin/check.sh R<n> --routes`, with every check equal, then commit.
- [ ] **Step 8: The end of the phase.**
  - Run: `bin/check.sh R-end --full`.
  - Expected: C10's per-binary totals equal the baseline's.

### Task 3: `proxy/poller.rs` becomes `proxy/poller/` (phase P)

**Files:** `litegen-core/src/proxy/poller.rs`, becoming `proxy/poller/{mod.rs,poller_tests.rs,terminal.rs,credentials.rs,budget.rs,row.rs}` (split-plan §3.3), and `engine_boundary_tests.rs`, where `"poller.rs"` becomes `"poller/"`.

- [ ] **Step 1: P1, the rename and the boundary entry.** `bin/check.sh P1`, then commit.
- [ ] **Step 2: P2.** `poller_tests` moves to `poller/poller_tests.rs`, de-indented. It has no multi-line strings (split-plan §2 rule 6). `bin/check.sh P2`, then commit.
- [ ] **Step 3: P3, then P4.** P3 is `terminal.rs`, `credentials.rs` and `budget.rs`; P4 is `row.rs`. Each gets `bin/check.sh P<n>` and a commit.
- [ ] **Step 4: The end of the phase.** `bin/check.sh P-end --full`, with the totals equal. P5, splitting `poller_tests.rs`, is skipped.

### Task 4: `api/handlers/mod.rs`, part 1: leaves and shared helpers (H1–H9)

**Files:** `litegen-core/src/api/handlers/mod.rs` and the new `handlers/{extract.rs,respond.rs,tests/…,catalog.rs,system.rs,logs.rs,keys.rs,webhooks.rs,buckets.rs,files.rs}` (split-plan §3.1, Appendix A).

**Interfaces:**
- `handlers/mod.rs` gains `mod x; pub use x::*;` per child. `buckets` uses `pub(crate) use`, since it has no `pub` item.
- `api/openapi.rs`, `api/mod.rs` and external callers are unchanged.

- [ ] **Steps 1–9: H1 to H9, in split-plan §4's order, one commit each.**
  - H2 moves the three router-level suites into `handlers/tests/`, with `use super::*` becoming `use super::super::*`, and fixes `build_state`'s four callers once.
  - H3 moves `served_schema_tests` inline; it holds multi-line YAML.
  - After each step: `bin/check.sh H<n> --routes`, with every check equal, then commit.
- [ ] **Step 10: The end of part 1.** `bin/check.sh H9-end --full`, with the totals equal.

### Task 5: `api/handlers/mod.rs`, part 2: generations, submit, videos, models3d, images (H10–H14)

**Files:** `handlers/generations/{mod.rs,cancel.rs}`, `handlers/submit/{mod.rs,refs.rs,record.rs,quota.rs}`, `handlers/videos.rs`, `handlers/models3d/{mod.rs,status.rs}` and `handlers/images/{mod.rs,late.rs,keep.rs,edit.rs}` (split-plan §3.1).

**Interfaces:**
- Second-level `mod.rs` files re-export with `pub use sub::*` where outside callers need a sub-file: `submit/*`, `models3d/status.rs` and `generations/cancel.rs`.
- `images/late.rs`, `keep.rs` and `edit.rs` are imported privately.

- [ ] **Steps 1–5: H10 to H14, one commit each.** `edit_mask_tests` moves inline, since it holds multi-line YAML. After each: `bin/check.sh H<n> --routes`, then commit.
- [ ] **Step 6: The end of the phase.**
  - Run: `wc -l litegen-core/src/api/handlers/mod.rs` and `bin/check.sh H-end --full`.
  - Expected: `mod.rs` is about 450 lines, holding the router functions, the `mod` lines and the re-exports, and the totals are equal.

### Task 6: `db/`: renames, shared rows, conformance tests, value types (D1–D4)

**Files:**
- Renamed: `db/sqlite.rs` to `db/sqlite/mod.rs`, `db/postgres.rs` to `db/postgres/mod.rs`, and `db/trait_def.rs` to `db/traits/mod.rs`, with `mod trait_def` becoming `mod traits`.
- New: `db/rows.rs`, `db/conformance.rs` and `db/traits/<domain>.rs`, holding value types only.
- Path fixes: the 5 `super::trait_def` and 8 `crate::db::trait_def` references (split-plan §4 D1).

- [ ] **Steps 1–4: D1 to D4, one commit each.**
  - D2 moves the 49 shared row items from `sqlite/mod.rs` to `db/rows.rs`, and postgres's imports point at `crate::db::rows::…`.
  - D4 keeps `db/mod.rs`'s `pub use` names unchanged through re-exports.
  - After each: `eval "$(bin/services.sh)"; bin/check.sh D<n>`. The Postgres, Redis and S3 suites must *run*, not skip; check that their tests appear in C3 with non-zero run counts.
  - Then commit.

### Task 7: `DatabaseStore` as a supertrait (D5–D6, structural)

**Files:**
- `db/traits/mod.rs` and `db/traits/<domain>.rs`;
- `db/sqlite/mod.rs` and `db/postgres/mod.rs`;
- `db/mod.rs`, which gains `pub mod prelude` and the sub-trait re-exports;
- the 8 test doubles;
- about 49 caller files, which gain `use crate::db::prelude::*;`, following the compiler;
- `access/mod.rs:567`, the fully qualified call;
- the 14 doc links (split-plan §3.4, §4 D5).

The callers are in files outside the original five: `tests/*.rs`, `proxy/tenant_files.rs`, `proxy/webhook.rs`, `access/`, `management/` and `mcp/oauth`. They're in litegen-86's claimed area, and no other session has open work there (ledger, 10:3x).

**Interfaces:**
- Produces ten `#[async_trait] #[allow(clippy::too_many_arguments)] pub trait <Domain>Store: Send + Sync` traits, with the domains and their method lists per split-plan §3.4.
- `pub trait DatabaseStore: <all ten> + Send + Sync` keeps its 6 core methods.
- `dyn DatabaseStore` keeps working everywhere. The `crate::db::prelude` module re-exports the ten sub-traits.
- Plan 2 relies on the sub-trait named `AccountStore`, in `db/traits/accounts.rs`. It holds today's user, login-attempt, session, invitation, reset-link and member methods. `OrgStore: AccountStore` holds the org methods.

- [ ] **Step 1: D5, in place.** Regroup the declarations and impls into sub-trait blocks verbatim, then follow the compiler for imports.
  - Run: `bin/check.sh D5`.
  - Expected: every check equal. C8's residue may contain only trait and impl headers plus `use` lines.
  - Commit: `refactor(db): DatabaseStore as a supertrait of domain traits`.
- [ ] **Step 2: D6.** Each trait block moves to its `traits/<domain>.rs`. `bin/check.sh D6`, then commit.

### Task 8: Per-domain store files (D7–D16)

**Files:** `db/sqlite/<domain>.rs` and `db/postgres/<domain>.rs`, one pair per domain. Domain-only helpers move with them. For accounts, those are `live_sign_in_guard`, `live_sign_in_query`, `end_sign_ins`, `insert_user`, `fetch_user` and `revoke_pending_invitations_in`.

- [ ] **Steps 1–10: D7 to D16, one commit per domain.** Each runs `eval "$(bin/services.sh)"; bin/check.sh D<n>` with every check equal, then commits.
- [ ] **Step 11: The end of the plan.**
  - Run: `bin/check.sh split-end --routes --full` and `wc -l` over the six original paths' new folders.
  - Expected:
    - every check equals the baseline;
    - no file in the six folders is over about 2,000 lines, except test files, which the ledger notes;
    - the ledger records the totals.

**After task 8:** the controller writes plan 2, the account layer, against the new layout, and the user reviews it. The full gate (C11) and the push run at the end of plan 2.
