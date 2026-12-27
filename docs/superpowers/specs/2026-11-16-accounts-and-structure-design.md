# Accounts made structural, and the large files split: design

Date: 2026-11-16. Author: litegen-86, at the user's request. Base: 3d-models `6cbdba3`.

**Status of §4, 2026-12-23: its bugs are fixed, by a smaller design.**
- **In:** everything §4.9 lists, with a test for each on both databases; §4.8's revoked keys (migration 046); the first three changes of §4.10.
- **How it was done instead of §4.2 to §4.4:** each account write is one function in `db/accounts.rs`, written once and compiled for both databases. It takes its locks in one order (the organization, the accounts by id, then what hangs on them) and decides from what it reads under them. A write that finds its account changed is decided again, three times at most, and then answers `409 changed_meanwhile`.
- **Not built:** the `accounts` module and its serializable runner; the three nets of §4.7; §4.6's indexes, which only serializable reads need; the end of the triggers from migrations 042 and 043 (§4.5); the delete of an organization in two steps (§4.12); the stress test (§4.11). Only a password change, a disconnect, an invitation and a reset link check inside the write that the sender is still signed in (§4.10).
- **What that leaves open:** no bug known. A write added later can still leave out the lock order or a check without a test noticing, which the nets were meant to prevent.

Research behind this design is in `.superpowers/sdd/2026-11-16-refactor/`:
- `research.md`: concurrency patterns, with sources.
- `inventory.md`: today's account layer. It covers 54 invariants, every write path (W1-W22), the checks, the lock graph and the fragility.
- `split-plan.md`: the file-split analysis.

## 1. Intent

The user wants to release something stable. Two things stand in the way.

**The account and permissions layer is correct today only by care, not by construction.** This layer covers roles, memberships, ownership, activation, reset links, invitations, sign-ins and API keys. Correctness under concurrent requests rests on four things:
- row locks taken in a hand-chosen order (Postgres only);
- triggers that delete reset links when roles change;
- `INSERT … WHERE EXISTS (… FOR SHARE)` guards against requests already in flight;
- authorization checks run in handlers before the writing transaction.

Each of these is written twice, once per backend. Eight review rounds found races there, and each fix round added one or two new ones. `inventory.md` §5 shows the result: 23 invariants rest only on a check outside the writing transaction, and one rests only on triggers. Reading the code turned up more problems:
- orgs left with no Owner;
- a deactivation that hits the new Owner;
- two deadlocks;
- revoked API keys that can be unblocked;
- an inactive account joining through an invitation;
- a deletable default org.

The user asked for this layer to be made "extremely strong".

**Five source files are too large to maintain:**
- `api/handlers/mod.rs`: 10,394 lines;
- `proxy/poller.rs`: 5,120;
- `db/sqlite.rs`: 4,680;
- `proxy/router.rs`: 4,487;
- `db/postgres.rs`: 3,921.

The user asked for these to be split following Rust practice, with tests proving that behaviour before and after is the same. About 630 code comments cite review history; that history belongs in commits.

## 2. Goals

1. **Correct under every interleaving, by construction.** Every change to account authority runs as one command in one serializable transaction that retries on conflict. The command loads its inputs, checks the policy, writes, applies the change's consequences and audits, all inside that transaction. The same logic runs on both backends.
2. **Hard to get wrong later.** The "one way in" rule is enforced by the compiler (visibility and capability types), by a scanner test, and by the database itself (a Postgres trigger that refuses an unserialized write to the authority tables).
3. **What a change revokes is decided in one place.** Each change of authority (role, membership, ownership, activation, recovery, password) has one consequences function. It runs inside the command's transaction and applies today's rules exactly. This replaces the 042 and 043 delete triggers and the revokes that handlers run before the write.
4. **Every bug found by the research is fixed**, each pinned by a test seen red first (§4.9).
5. **The other invariants in `inventory.md` §5 are kept**, along with the API's shapes and error codes, except where §4.10 lists a deliberate change.
6. **The five files are split into domain modules.** Each move is a pure move proven identical (§5).
7. **Review-round citations are removed** from comments, keeping each comment's explanation.

## 3. Non-goals and anti-goals

**Non-goals:**
- New features.
- Changes to providers, the catalog, the 3D pipeline, billing or the hot sign-in paths: session lookup, the session insert at login, OAuth code and token exchange, `touch_last_login`, `bump_session_expiry`. Those stay READ COMMITTED, and the existing `sign_in_epoch` stamps already make them safe.
- OAuth identity linking (`oauth_*_id`) stays where it is, since it needs control of the account's verified email.

**Anti-goals:**
- A behaviour change that slips through a "refactor" unnoticed.
- One giant commit.
- A design where each future change still needs a whole-system lock analysis.
- Account tests that pass on SQLite while Postgres behaves differently. Today every handler test runs on SQLite only.

## 4. The account layer

### 4.1 Approaches considered

Full comparison in `research.md` §7.

| | Correct under all interleavings | Hard to break later | Cost |
|---|---|---|---|
| A. Today: hand lock order, triggers, `FOR SHARE` guards, checks in handlers | no | no | none now, high review cost forever |
| B. A single "lock the account rows first" helper at READ COMMITTED | only where every read is locked; FK and trigger locks and phantoms escape it | medium | medium |
| C. SERIALIZABLE + retry (Postgres), `BEGIN IMMEDIATE` (SQLite), checks inside the transaction | yes, for transactions that run serializable and read their inputs inside | high, with a choke point | medium |
| D. One global advisory lock per account write | yes, while every writer takes it | medium (advisory) | medium; serializes all admin writes |
| E. Version stamps alone | yes for links, invitations and sessions; partial for direct changes | medium | medium |

**Chosen: C, behind a choke-point module.**
- **C** gives one-transaction-at-a-time reasoning on both backends. SQLite is serializable already.
- **The choke point,** with its compiler, scanner and database nets (§4.7), makes it impossible to write authority tables any other way.

**The stamps already in place stay.** Sessions, OAuth codes and grants are written on hot paths at READ COMMITTED, and they are validated at use against `users.sign_in_epoch`, which works.

**New per-account stamps for links and invitations (E) were considered and dropped.** The builder check showed that one counter per account revokes more than today's rules do. It would kill an issuer's links when the issuer joins another org, and an inviter's invitations on a promotion or a change in another org. Those are invariants 18 and 27, and the README. Scoping stamps to exactly today's rules would rebuild those rules as counters.

Under C, stamps aren't needed for correctness. Every writer of links, invitations and memberships runs serializable, and the guard (§4.7) enforces that. So an insert racing the change that should revoke it is caught by SSI and retried. The rules stay explicit in Rust (§4.5), exactly as they are today.

The user handed the choice of approach to me ("do whatever makes it extremely strong").

**Fallback** if 40001 retries ever prove noisy: swap C for D (an advisory transaction lock at READ COMMITTED, plus a guard that checks `pg_locks`). Everything else stays.

### 4.2 The `accounts` module (server side)

`litegen-core/src/accounts/` is new top-level server code. It isn't on `ENGINE_DIRS`, and the engine never names it.

**What it owns.** It holds every write to:
- `organization_members`, `invitations` and `password_resets`;
- `users` rows (insert and delete) and their authority and credential columns: `role`, `is_active`, `password_hash`, `sign_in_epoch`;
- the revocations of sessions, grants and codes that its commands perform;
- the final step of an org's delete (§4.12).

API keys are not part of it (§4.8).

**Commands.** Each command is one async function, named for what the caller does:
- members and roles: `change_member_role`, `remove_member`, `leave_org`;
- account state: `set_user_role` (the single-tenant `PATCH /v1/users`), `deactivate`, `reactivate`;
- ownership: `transfer_org_owner`, `transfer_deployment_owner`;
- reset links: `issue_reset_link`, `confirm_reset`;
- invitations: `create_invitation`, `revoke_invitation`, `accept_invitation` (password and OAuth);
- the rest: `change_own_password`, `sign_up_first_owner`, `create_org_with_owner`, `finish_org_delete`.

**What a command takes and returns.** A command takes the acting principal (master key, session, OAuth grant or API key, with its sign-in id) and its inputs. It returns an outcome, or an `AccountError` carrying the HTTP status, code and message that the handler sends unchanged.

**What handlers keep.** Handlers do only this:
1. authenticate (the middleware, unchanged);
2. parse the request;
3. call the command;
4. answer;
5. fire hooks and webhooks after the commit.

**The shape of every command:**

```rust
accounts::run(store, async |tx| {
    let state = tx.load_…(…).await?;               // read every input inside the transaction,
                                                   // the acting sign-in's liveness included
    policy::…(&state, principal)?;                 // the pure rules (auth::permissions), unchanged
    change::role_changed(tx, org, user, role).await?; // the write, plus its consequences (§4.5)
    tx.audit(entries).await?;                      // audit rows in the same transaction
    Ok(outcome)
}).await
```

Pure policy stays in `auth::permissions`, where the middleware also uses it.

### 4.3 The runner

`accounts::run` begins the transaction through the backend:
- Postgres: `begin_with("BEGIN ISOLATION LEVEL SERIALIZABLE")`;
- SQLite: `begin_with("BEGIN IMMEDIATE")`. sqlx 0.8.6 has `begin_with`.

It then runs the closure (a Rust async closure; the pinned toolchain is 1.99.1) and commits.

**What it retries:**
- Postgres: SQLSTATE `40001` (serialization_failure) and `40P01` (deadlock_detected), whether raised by a statement or by the commit.
- SQLite: `SQLITE_BUSY` (`code & 0xff == 5`) after `busy_timeout`.

**How it retries:**
- at most 5 attempts;
- full-jitter backoff, starting at 10 ms and capped at 200 ms;
- the connection goes back to the pool between attempts.

**Never retried:** a commit whose outcome is unknown (the connection was lost during `COMMIT`). That ends as a 500.

**When retries run out:** the error is `AccountError::Busy`. It answers `503 account_busy` with `Retry-After: 1`, documented once in the management API docs, not on every route. At admin volume this should never show; a test pins it with a fault hook.

**The closure must be pure apart from `tx`.** Audit rows go inside it through `tx.audit`. Hooks, webhooks and anything else outside the database run after `run` returns. A test-only hook (`cfg(test)`) can pause a command after it has loaded its inputs, so tests can force interleavings.

### 4.4 Backend primitives

Each backend implements one small trait, `AccountTx`, in its own accounts file (`db/postgres/accounts.rs` and `db/sqlite/accounts.rs` after the split). The trait has plain reads and writes with no explicit locks:
- **Accounts:** `user`, `user_by_email`, `memberships_of`, `membership`, `owners_of`.
- **Sign-ins:** `session_live`, `grant_live`.
- **Links and invitations:** `reset_link_by_hash`, `invitation_by_hash`, `insert_reset_link`, `void_reset_links_of`, `use_reset_link`, `insert_invitation`, `revoke_invitations`, `use_invitation`.
- **Users:** `insert_user`, `set_role`, `set_active`, `set_password`.
- **Memberships and orgs:** `insert_membership`, `set_member_role`, `delete_membership`, `insert_org`, and `delete_org`, the final step of §4.12.
- **Sign-ins:** `bump_sign_in_epoch`, `end_sign_ins`. These end grants before their tokens, the order the grant revoke uses (§4.9 item 4).
- **Audit:** `audit`.
- **Transaction:** `commit`, `rollback`.

`DatabaseStore` gains `begin_account_tx()`. The value it returns can be built only by the backends, and its constructor is visible only to the accounts code. So outside the module, nothing can write these tables in a way that compiles.

The command logic, its order and the consequences (§4.5) are written once, in `accounts/`. Only the SQL of each primitive is written twice. Commands write memberships, roles and activation only through the consequences functions, never through a bare primitive. Module privacy enforces that where it can, and a unit test of the `change` module covers the rest. Today the order itself differs between backends: the reset issue and the confirm each run in a different order (`inventory.md` §7.4).

**Removed from `DatabaseStore`:** the old write methods. These are `update_user_with_revoked`, `update_user`, `update_member_role`, `remove_org_member`, `transfer_org_owner`, `transfer_deployment_owner`, `transfer_owner`, `create_password_reset(_from)`, `confirm_password_reset`, `mark_password_reset_used`, `create_invitation(_from)`, `accept_invitation`, `revoke_invitation(s)`, `revoke_pending_invitations`, `change_own_password`, `create_first_owner`, `create_org_with_owner`, and the test-only `create_user`, `add_org_member`, `mark_invitation_used` and `delete_invitation`.

Tests seed data through commands acting as the master key, or through a `cfg(test)` seeding module that the scanner allows.

### 4.5 Consequences: what each change revokes

`accounts::change` has one async function per kind of change. Each makes the change and applies everything that change revokes today, in the command's transaction:

| Change | Write | Consequences (exactly today's) | Invariants |
|---|---|---|---|
| `role_changed(org, user)` (members, single-tenant `users.role`, transfers) | membership role, and `users.role` where today's path writes it | delete the user's unused links, and the unused links the user issued. Revoke the invitations the user sent in that org when the new role can't invite (reason `inviter_role_changed`). | 18, 27 |
| `joined(org, user)` (accept, org create, signup) | insert the membership | delete the user's own unused links. Nothing from the user as an issuer. | 18 |
| `removed(org, user)` | delete the membership | delete the user's unused links and the ones they issued. Revoke the invitations they sent in that org and the ones sent to them (`member_removed`). In single-tenant mode, removal from the last org ends their sessions. | 18, 27, 38 |
| `deactivated(user)` | `is_active = false` (also for an already-inactive account) | end sign-ins and move the epoch on. Delete the user's unused links and the ones they issued. Revoke the invitations they sent, in every org (`inviter_deactivated`). | 32 |
| `reactivated(user)` | `is_active = true` | move the epoch on | 33 |
| `recovered(user)` (reset confirm) | the password, plus `is_active = true` | use the link, end sign-ins, move the epoch on, delete the links the user issued, and revoke the invitations they sent (`inviter_reset`). Keep the keys. | 20, 22 |
| `own_password_changed(user, keep_session)` | the password, written only while nothing moved since the check | end the other sign-ins, keep the sending session, move the epoch on, and delete the links the user issued. Keep the invitations. | 31, 36 |
| `link_issued(target)` | insert the link | void the target's older unused links. On every backend only one link survives, since issues serialize. | 17 |

The builder derives each row's exact effects from today's code and its tests (`inventory.md` §2.2 and §5). Those tests must stay green, without changes to their assertions.

**Re-checks at use, inside the transaction.** These are defense in depth, and today's semantics:
- **Confirm** re-runs `issuer_may_still_issue` and checks expiry.
- **Accept** re-runs `sender_may_still_invite`, checks expiry, and refuses an inactive existing account.

**The 042 and 043 delete triggers are dropped** in migration 045. A sweep in the existing retention or cron loop deletes expired links and used links older than a day.

### 4.6 Indexes

Under SSI a sequential scan takes a relation-wide predicate lock, which makes retries far more likely, so these indexes are added:
- `invitations(invited_by)`, `invitations(email)` and `invitations(org_id)`, unless one exists;
- any index the commands' reads need, confirmed with `EXPLAIN` in a test or a note.

`password_resets(user_id)`, `password_resets(issued_by)` and `organization_members(user_id)` already exist.

### 4.7 Enforcement: three nets

1. **The compiler.** The primitives exist only on `AccountTx`, and only `accounts::run` can create one.
2. **A scanner test,** `accounts_boundary_tests.rs`, in the style of `engine_boundary_tests.rs`. It fails if SQL that writes an authority table or column appears outside these places:
   - `src/accounts/`;
   - the two backend accounts files;
   - migrations;
   - the `cfg(test)` seeding module.
   It also forbids `FOR SHARE`, `FOR UPDATE` and `FOR NO KEY UPDATE` on those tables anywhere, since nothing should need them.
3. **The database (Postgres).** Migration 045 adds `litegen_require_serializable()` as a **row-level** `BEFORE` trigger, so a cascade that affects no rows never fires it:
   - INSERT, UPDATE or DELETE on `organization_members`, `password_resets` and `invitations`;
   - INSERT or DELETE on `users`;
   - UPDATE of `role`, `is_active`, `password_hash` or `sign_in_epoch` on `users`.

   It raises unless `current_setting('transaction_isolation') = 'serializable'`. This is the PostgreSQL docs' own advice for SSI, and SSI protects only serializable writers.

   **Manual SQL and future migrations** that write these tables must start with `SET TRANSACTION ISOLATION LEVEL SERIALIZABLE`. The rules file, the RUNBOOK's manual SQL and the migration header say so.

   **Rolling upgrades (my call, documented in the RUNBOOK and release notes).** Once 045 has run, replicas still on the previous release are refused every account change until they're replaced. That covers sign-ups, invitations, accepts, role changes, resets and password changes. Old code then can't make an unprotected account write, so nothing is lost or corrupted, but those requests fail for the few minutes of the rollout. Only multi-replica Postgres deployments see this.

### 4.8 API keys: revoke versus block, outside the accounts module

Keys stay at READ COMMITTED, outside `accounts`. Every billed request updates the key's row (`api_keys.tokens_used`, `reservations_sql.rs:277-330`). A serializable revoke of a busy key, which is just what a stolen key is, could keep losing to those updates and answer 503 exactly when it matters.

Each key state change is one guarded statement instead. Under READ COMMITTED a single statement re-checks its own `WHERE` against the latest row version, so it's atomic.

Migration 045 adds `api_keys.revoked_at`:
- **Revoke** (`DELETE /v1/keys/{id}`) runs `SET revoked_at = COALESCE(revoked_at, now()), is_active = false`. A revoked key never works again: auth refuses it whatever `is_active` says.
- **Unblock, or a `PATCH` setting `is_active: true`,** runs `… WHERE id = $1 AND revoked_at IS NULL`. No row updated on a revoked key answers `409 key_revoked`.
- **A block** stays reversible, as now.
- **Key detail answers** gain `revoked_at`. That changes the OpenAPI, so the SDKs are regenerated.
- **Making a key and setting its owner** become one transaction, replacing the clean-up revoke at `mod.rs:3537`.

**Backfill.** An inactive key whose latest audit entry is `key.block` stays blocked. Every other inactive key counts as revoked. That fails closed: a key wrongly treated as revoked costs a new key, while a revoke wrongly treated as a block is a security hole.

### 4.9 Bugs fixed

Each is pinned by an outcome test seen red before its fix.
1. Hosted member role change or removal racing a transfer leaves the org with no Owner. Every Owner check now runs inside the transaction.
2. A deactivation racing a transfer deactivates the new Owner.
3. Deadlock: a reset confirm against member writes that don't lock the account row (R89 KI-1).
4. Deadlock: ending sign-ins locks tokens then grants, while revoking a grant locks the grant then its tokens. `end_sign_ins` changes to grants then tokens, and conflicts become retries.
5. Deadlock: an org transfer against an org delete. The transfer and the delete's final step (§4.12) are both commands, so a conflict is retried.
6. A revoked key can be brought back by unblock or PATCH (§4.8).
7. Accepting an invitation by password with an inactive existing account adds the membership. It now answers `400 account_inactive`, which the dashboard already maps.
8. The default org can be deleted. It now answers `409 cannot_delete_default_org`.
9. An expired reset link is refused only in the handler. The check moves into the confirm's transaction.
10. Two links issued at once both stay usable on Postgres. Only one survives now.
11. Accept re-checks the sender outside its transaction. The check moves inside.
12. Every remaining handler-side check moves into its command, keeping its code and message. These are the outrank rules, the Owner refusals, the single-tenant Owner's protection, "a transfer goes only to an active account", and expiry. That covers invariants 3, 4, 6, 8, 9, 10, 11, 21, 26 and 35.

### 4.10 Deliberate behaviour changes

All go in the release notes.
- A revoked key can't be unblocked (`409 key_revoked`).
- The default org can't be deleted (`409`).
- Accepting with an inactive existing account answers `400 account_inactive`.
- When retries run out, `503 account_busy` (practically never).
- During a rolling upgrade to this release, replicas still on the old release refuse account changes until they're replaced (§4.7).
- Deleting an org removes its data first and the org itself last (§4.12). A failure part-way leaves an org that its Owner can delete again.
- A sign-in that ends mid-request can no longer land any account write. Today only three writes re-check that (`inventory.md` §4); now every command reads the sender's sign-in inside its transaction.

### 4.11 Tests

- **Every command runs on both backends.** A shared suite, generic over the store, as `trait_def.rs`'s shared tests are. Postgres runs through `LITEGEN_PG_TEST_URL` in the gate.
- **Outcome tests for every race in §4.9 and for the known ones in `review.md`.** The cfg(test) pause hook holds two commands after their loads, then releases them. The test asserts the final state, never lock waits.
- **A stress test on both backends:** N tasks run random commands, then these invariants are checked:
  - exactly one Owner per org;
  - no link or invitation was used after a change that revokes it (§4.5);
  - every applied change satisfied the outrank rule in the state its transaction read;
  - every change has its audit row.
- **Lock-mechanism tests are replaced** by outcome tests. This covers the `pg_blocking_pids` waits and `account_rows_are_locked_before_links_and_memberships_against_postgres`. Every other existing test stays green, with only setup edits where it seeded through a removed method.

### 4.12 Deleting an org

Today one READ COMMITTED transaction (`delete_organization_once`, PG:146-195, retried on 23503 and 40P01) deletes everything:
- request logs, the outbox, generations (read `FOR UPDATE` by `record_tenant_files`), keys, audit, credentials and apps;
- the memberships and invitations;
- the org row.

Several of those tables have READ COMMITTED writers on every request: the poller, billing, request logs and the dispatcher. A serializable transaction over all of it would raise 40001 under live traffic. So the delete runs in two steps, in this order:
1. **The purge,** at READ COMMITTED with today's retry loop. It does everything today's delete does except the memberships, the invitations and the org row. It's idempotent.
2. **`accounts::finish_org_delete`,** a serializable command. It re-checks the permission (the Owner or the master key; never the default org, §4.9 item 8), deletes the invitations, applies `removed` (§4.5) to each member, and deletes the org row. Cascades from it reach only rows the purge left, which are keys made during the purge, if any.

A failure in step 1 leaves the org whole, with its members, so its Owner can send the delete again. A failure in step 2 leaves the members and an emptied org, and sending the delete again finishes it. Before step 1, the handler checks the permission. Step 2 checks it again, inside its transaction.

### 4.13 Documentation

- README: the "Password resets" and invitations sections, and the key revoke versus block.
- RUNBOOK:
  - the manual SQL runs SERIALIZABLE;
  - the rollout note;
  - the compromised-account audit list gains `provider.decrypt_credentials`, `org.provider_credential.delete` and `app.access.revoke_links`.
- `docs/management-api.md`: `503 account_busy` and `409 key_revoked`.
- `docs/scaling.md`: the trigger list (042 and 043 gone, the guard added).
- Migration headers.
- The rules files.

## 5. The large files

The detail, with line maps and the move sequence, is in `split-plan.md`.

**Principles:**
- Each step is a **pure move**: nothing changes but paths, `use` lines and visibility.
- Each move is its own commit.
- The splits land before the account work.

### 5.1 Layouts

- **`api/handlers/mod.rs`** becomes one module per OpenAPI tag:
  - `images/`, `videos.rs`, `models3d/`, `generations/`, `files.rs`, `buckets.rs`, `catalog.rs`, `system.rs`, `keys.rs`, `webhooks.rs`, `logs.rs`;
  - the shared `submit/`, `extract.rs` and `respond.rs`.

  `mod.rs` keeps the router functions (about 450 lines) and re-exports each module (`pub use x::*`). So `api/openapi.rs` and every caller stay unchanged. Production code ends at line 7747; the tests after it move beside the code they test.
- **`proxy/poller.rs`** becomes `proxy/poller/`: `mod.rs`, `row.rs`, `terminal.rs`, `credentials.rs`, `budget.rs` and `poller_tests.rs`.
- **`proxy/router.rs`** becomes `proxy/router/`: `mod.rs`, `image.rs`, `video.rs`, `model3d.rs`, `rehost.rs` and `error.rs`, each with a sibling `*_tests.rs`.
- **`db/sqlite.rs` and `db/postgres.rs`** become `db/sqlite/` and `db/postgres/`. Each gets a `mod.rs` and ten domain files, among them the `accounts.rs` that section 4.4 needs. The 49 row types Postgres imports from SQLite move to a shared `db/rows.rs`.
- **`db/trait_def.rs`** becomes two pieces:
  - `db/traits/`: `DatabaseStore` as a supertrait of ten domain sub-traits;
  - `db/conformance.rs`: the shared tests both backends run.
- **The engine boundary:** `router` and `poller` become folder entries on `SERVER_PROXY_FILES`.

**Why sub-traits beat one impl delegating to free functions.** With sub-traits, method bodies move verbatim, the 316 uses of `dyn DatabaseStore` compile unchanged, and any slip is a compile error. The cost is small:
- about 49 files gain an import, which a `crate::db::prelude` can keep to one line;
- 8 test doubles are regrouped;
- one fully qualified call is fixed;
- 14 doc links are fixed.

The delegating version needs 334 hand-written stubs. Those compile even when wired to the wrong method, and they keep five copies of every signature.

**Untouched:** `api/handlers/convert.rs`, `store/mod.rs` and `mesh/`. So `packages/3d-converter/core/tests/handler_tripwire.rs`, which hashes items in the first two, needs no re-pin.

### 5.2 Proving before = after

**First,** add a permanent test, `every_documented_operation_is_routed`. It checks that every OpenAPI operation answers on the real router with something other than the router's 404 or 405. Then record a baseline at `6cbdba3`. After every move, the checks are:
1. The OpenAPI JSON the binary serves, compared byte for byte. All 149 operations have explicit tags, so a move can't change it.
2. `docs/mcp/tools.md` against `cargo run --example mcp_tools_doc`.
3. The test inventory:
   - counts per test binary;
   - names, compared exactly after the move's declared renames of module paths.
4. Every test, clippy `-D warnings`, and the engine boundary test.
5. A route-status table: each documented route's status for an unauthenticated request, which must be identical.
6. A moved-lines diff: the multiset of the move's non-blank lines, minus `use`, `mod` and visibility lines, must be the same before and after.

The last check is the full gate: core, then jobs, then Docker.

**Renames** use `git mv` followed straight away by the step's commit, if commits are approved. Otherwise they use plain `mv`, so nothing is left staged.

## 6. Comments

`split-plan.md` counts the citations.
- **Removed:** citations of review rounds, sweeps, dated reviews and ledger items, such as "review round 7, finding 3", "(sweep of 2026-11-16)", "review of round 8", "(review 2026-11-11, P14)" and "R89 KI-1". Each comment keeps its explanation; 602 of them drop cleanly.
- **Reworded:** the 6 comments that need it.
- **Deleted:** the 1 comment that is only history.
- **Also removed:** bare finding codes that point only at a review or ledger, such as "(P11)", "(R7)", "Review A2" and "SEC-INVITES", which no committed doc defines. The 185 in `mesh/` are review history too ("fix round 1", "final review, Minor 10"), so they go. Those edits touch comments only, and the converter jobs in the gate cover them.
- **Kept:** references to committed design documents, such as "Ruling B39" or a spec's name, which point at a durable record of the decision.
- **The one citation the public OpenAPI shows,** at `types/mod.rs:2952`, goes too, with the SDK regen.
- **Account-layer comments** are rewritten by the account work itself.

The rules file `.claude/rules/working-in-this-repo.md` gains one line: comments explain why, and review history goes in commits and ledgers.

## 7. Order of work and verification

1. **Safety net.** Snapshot the characterization outputs at `6cbdba3`, and add a route-inventory test if none exists.
2. **The splits.** `api/handlers/mod.rs` first, then the database stores, then the router and the poller. One commit per move, each proven identical.
3. **The account layer, in stages:**
   1. the runner and its retry classification;
   2. migration 045 (`api_keys.revoked_at` with its backfill, the indexes, the guard trigger, and dropping the 042 and 043 delete triggers), landed together with the consequences functions that replace those triggers;
   3. the commands one at a time, known races first, each test-first;
   4. the key revoke and block fix;
   5. the org delete in two steps;
   6. the scanner test;
   7. the old trait methods removed.

   Each stage is a commit.
4. **Comment clean-up and docs.**
5. **Verification and review.**
   - The full gate: every CI job through `.superpowers/sdd/2026-11-16-release/gate/` with the shared cargo lock, including converter, converter-app, viewer and price-api.
   - The Postgres tests for real.
   - The SDK regen, if the OpenAPI changed (it does for `revoked_at`, `409 key_revoked` and `503`).
   - An independent review of the account layer.

**Commits:** one per verified step, if the user agrees (asked 2026-11-16 10:3x). No attribution lines.

## 8. Left to the builder

- Exact primitive signatures, and the names of the error and outcome types.
- The sweep's schedule.
- Backoff constants within the stated bounds.
- Test-file layout.
- How the purge (§4.12 step 1) shares code with today's `delete_organization_once`.
- The fault and pause hooks' design, within `cfg(test)`.
