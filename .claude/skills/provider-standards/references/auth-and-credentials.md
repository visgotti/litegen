# Auth and credentials

The user configures provider keys in the dashboard, or through the management
API, and expects every model of that provider to work right away, in every
family. This file explains what makes that true.

## Contents

- [Schemes](#schemes)
- [The adapter pattern](#the-adapter-pattern)
- [The key check](#the-key-check)
- [How a dashboard key reaches your adapter](#how-a-dashboard-key-reaches-your-adapter)
- [Adding a scheme or a credential field](#adding-a-scheme-or-a-credential-field)
- [Tests that prove it just works](#tests-that-prove-it-just-works)

## Schemes

Auth is a property of the vendor. It is declared in code
(`litegen-core/src/providers/auth/mod.rs`) and is never user-configurable;
users supply only credentials.

| `AuthSpec` | On the wire | `required_fields` | Dashboard `pool_field` | Used today by |
|---|---|---|---|---|
| `AuthSpec::bearer()` | `Authorization: Bearer <key>` | `api_key` | `api_keys` | luma image, runway image, recraft, minimax, bytedance, leonardo, kling (image and video, since 2026-11-03: "API Key authentication must be used to call Kling AI API"), tokenhub (image and video, since 2026-11-04: "鉴权方式为请求头 Authorization: Bearer YOUR_API_KEY"), alibaba (image and video; its `region` and a `workspace_id` in `extra` pick the host) |
| `AuthSpec::raw_header("<name>")` | `<name>: <key>` | `api_key` | `api_keys` | bfl `x-key`, ideogram `Api-Key`, pixverse `API-KEY`, google (image and video) `x-goog-api-key` |
| `AuthSpec::Header { name, value_prefix }` | `<name>: <prefix><key>` | `api_key` | `api_keys` | vidu `Authorization: Token <key>`, fal `Authorization: Key <key>` |
| `AuthSpec::QueryParam { name }` | `?<name>=<key>` | `api_key` | `api_keys` | none, and avoid it: a key in the URL ends up in error text and logs |
| `AuthSpec::AwsSigV4 { service, default_region }` | SigV4 over the body bytes | `key_id`, `key_secret`, `region` | `credential_sets` | bedrock |
| `AuthSpec::TencentTc3 { service, default_region }` | TC3-HMAC-SHA256 over the body | `key_id`, `key_secret`, `region` | `credential_sets` | hunyuan |

`apply()` handles the `Header` and `QueryParam` schemes. The
signing schemes need the finalized body bytes, so they go through
`sigv4::sign` or `tc3::sign` instead, and `apply()` returns an error if you
pass it one. A region is interpolated into hosts such as
`bedrock-runtime.{region}.amazonaws.com`, and BYO credentials are
tenant-controlled, so normalize it the way `normalize_aws_region` does: an
injected host is a security bug. Alibaba's workspace host has two such parts:
its region comes from a list, and its workspace must be one DNS label
(`is_host_label` in `image/alibaba.rs`).

## The adapter pattern

Every adapter that calls with a key holds one `VendorApi`
(`providers/vendor_api.rs`): where the vendor's API is, with which key,
through which client. It builds every request from that, and
`vendor_call::send` sends it. `video/vidu.rs` and `model3d/runway.rs` are
short examples.

```rust
pub struct AcmeProvider {
    api: VendorApi,
}

impl AcmeProvider {
    pub fn new() -> Self {
        // The provider's name, the documented production base, the documented
        // scheme, and how long one call may take.
        Self { api: VendorApi::new("acme", "https://api.acme.example", AuthSpec::bearer(), Duration::from_secs(60)) }
    }
}

// in `impl ImageProvider / VideoProvider / Model3dProvider for AcmeProvider`:
fn configure(&mut self, config: ProviderInstanceConfig) {
    self.api.configure(config);
}

fn is_configured(&self) -> bool {
    self.api.is_configured()
}

/// Whether the vendor takes the key (see "The key check").
async fn check_key(&self) -> KeyCheck {
    self.api.check_key(&KEY_QUESTION).await
}

// each request, with `use crate::providers::vendor_call::{job_id, send, Call};`:
let answer = send(self.api.post("v1/jobs")?.json(&body), "Acme", Call::Billed).await?.json()?;   // Call::Free for a poll
let id = job_id(&answer, "/id", "Acme")?;
```

`VendorApi` also has:

- `get(path)` and `request(method, path)`. A vendor whose every call carries a
  header of its own (Runway's API version) wraps `request` once;
- `request_to(method, url)`, for a URL the vendor named for a job. The key
  goes along, so check first that the URL is the vendor's own
  (`same_origin_url`);
- `wire_model(id, native)`, the operator's `model_mapping`;
- `check_key_at(base, &KEY_QUESTION)`, for a vendor that answers the key
  question at another address than its calls go to (MiniMax's v2 API, fal's
  Platform API);
- `base()`, `creds()` and `config()`, for what the others don't cover.

A vendor whose requests are signed over their body (Bedrock, Tencent Cloud:
see `video/hunyuan.rs`) has its adapter hold the parts itself: `config`,
`auth`, `client` and an `Option<CredentialPool>`, whose key it takes with
`base.with_signing(pool.next())`. There, `configure` builds the pool only from
a list that isn't empty.

Notes:

- Use `ApiKeyPool::shared` / `CredentialPool::shared` on the request path,
  not `::new`. The shared constructors keep the rotation cursor process-wide,
  keyed by a credential fingerprint, so rotation survives the per-request
  rebuilds that BYO causes. With `::new` a weighted pool would always return
  its first key.
- `next()` turns once per job, not per call. The core runs every call for one
  job (its uploads, its submit, its polls, its cancel) in one
  `JobKey::scope`, and `next()` answers the job's own key inside it
  (`providers/key_pool.rs`). The row keeps a salted fingerprint of that key
  (`metadata.vendor_key`), so a poll in another process finds it. So take the
  key from the pool for each call and never store it on the adapter:
  `whatever_an_adapter_sends_for_one_job_goes_out_on_one_key` checks it.
- Vendor-specific auxiliary values, such as Bedrock video's `s3_output_uri`,
  stand beside the key: `ProviderCredentials.extra` (any other string key in
  the stored JSON), or among the operator's `options` where
  `SETTINGS_AMONG_OPTIONS` (`providers/mod.rs`) says so. Read one with
  `config.setting("…")`: an org's own credential never gets the operator's.
  List it under `settings` in `provider_catalog()`, and say `needs_setting: …`
  on each row that can't run without it. The listing, MCP, the quote and the
  generation then refuse a key that lacks it. The adapter's own refusal stays
  behind them, a `ProviderError::NotConfigured` that names the setting;
  `a_row_says_which_setting_its_adapter_asks_for` (`proxy/config_conformance.rs`)
  holds the two together.
- Read keys through `config.credentials` (via `creds()` and the pool), never
  through `config.api_key`. The three config sources fill different fields:
  YAML and env fill both; BYO fills `credentials` and `api_keys`; the live-test
  helper `api_key_cfg` fills `credentials` only. An adapter that reads
  `config.api_key` reports itself unconfigured in live tests and silently
  ignores a pool-only BYO key.
- **The operator's provider config reaches every adapter** (checked for all
  of them by `proxy/config_conformance.rs`):
  - `extra_headers`: `VendorApi::configure` puts them on its client (a signing
    adapter builds its own with `providers::api_client(timeout,
    &config.extra_headers)`). Every request to the vendor's API carries them;
    a header the request sets itself wins.
    `providers::api_client` returns a shared, memoized client, one per
    timeout and header set (`util/http_clients.rs`), so the instance the
    registry builds for one BYO call, or the poller for one row, reuses the
    vendor connections. Never download a result, or upload
    to a vendor's presigned storage URL, with that client: use an asset
    client (`image::fetch_result`, `model3d::download::ResultFiles`).
  - `model_mapping`: send the vendor's model id through
    `self.api.wire_model(&model.id, native)`
    (`providers::wire_model(self.config.as_ref(), …)` without a `VendorApi`),
    for an operation on a mesh or a clip too. Only the
    string on the wire changes; params, price and endpoint choice stay the
    row's. A vendor with no model id on the wire goes in
    `providers::NO_MODEL_ID`, and startup warns about mappings it can't use.
  - Redirects: that client follows one only within the vendor's own origin,
    since the key and `extra_headers` would go along.
  - A 429's `Retry-After` reaches the retry policy when the answer is read
    through `vendor_call` (`Answer::json`).
- Never attach credentials to a vendor's signed download URL. Those URLs
  often point at a CDN or object store that isn't the vendor's API host.
  Send auth there only when the vendor documents that it's required.

## The key check

`check_key()` asks the vendor whether it takes the key
(`litegen-core/src/providers/key_check.rs`). It answers `Accepted`, `Refused`
or `Unknown`, with one sentence for the operator.

**Pick the request** in the vendor's docs. Take the first of these it has:

1. a balance, credits or account endpoint;
2. a list of models;
3. a list of jobs, one item long;
4. a job id that can't exist, only when the docs tell "not found" apart from a
   refused key (Tencent, and fal behind a proxy).

Never ask with a request that could start, reserve or bill a job, even one that
looks sure to be refused. A vendor with nothing safe answers
`KeyCheck::unknown("…")`, and the message says there is no free way to check.

**Write it once per vendor**, under one adapter's imports, and ask it from
every family's adapter:

```rust
/// Acme's free question about a key: the account's credits.
/// @see <https://docs.acme.example/credits> (2026-12-23) — `GET /v1/credits`
/// @see <https://docs.acme.example/errors> (2026-12-23) — "401 | The API key is missing or invalid",
///   which a made-up key got (2026-12-23)
pub(crate) const KEY_QUESTION: Question = Question::get("Acme", "/v1/credits", |a| {
    a.body["credits"].as_f64().is_some_and(|credits| credits <= 0.0).then(|| a.no_credit())
});
```

`ask` sends it with the adapter's own client, base, auth and credential, so
`extra_headers`, a proxy and a key pool apply as they do to a generation. It
gives up after 10 seconds and keeps the key out of the message.
`.with(|request| …)` adds what else the vendor needs (Runway's version header,
Kling's dates). A vendor whose requests are signed builds the request itself
and calls `key_check::ask` (`image/bedrock.rs`, `video/hunyuan.rs`).

**Read the answer for what it says about the key**, not about the account or
the request. The closure returns `None` for the common reading (the statuses
below), or one of `Answer`'s verdicts where the vendor's own code says more:

| The vendor says | Verdict |
|---|---|
| 2xx with JSON | `accepted()` |
| 402, a balance of 0, or its own code for an account that can't pay | `no_credit()`: accepted, and the message says so |
| the key may not do the one thing the check asks (a missing scope or IAM action) | `not_permitted("list models")`: accepted, and the message says so |
| 401 or 403, or its own code for a key that is wrong, revoked or not allowed | `refused()` |
| a signed request's date is off | `wrong_time()`: unknown |
| 429, 5xx, no answer, or anything its docs don't explain | unknown |

A web page, or a block by the Cloudflare in front of the vendor, never reaches
the closure: it reads as unknown.

Statuses mislead more often than you'd think. Google answers a bad key 400.
PixVerse and Tencent answer it 200, with a code of their own. BFL and Luma
answer 403, and Kling answers 429 for an account in arrears. When a vendor
answers everything 200, accept only its own success code.

Don't write the refused case from memory. If the user allows it, one request
with a made-up key shows the exact status and body: put them in the test and in
the `@see` line, with the date.

Then add the vendor's row to the table in `docs/provider-config.md`,
"Checking a key": what the check asks for, and what it can't tell.

## A call that fails for its key

A provider may have several keys, and a request doesn't fail for one that can't
be used: the router sends the same call out on the next one, and leaves the
first alone for a while (`proxy/router/keys.rs`). `KeyTrouble::of`
(`litegen-core/src/providers/key_trouble.rs`) tells it whether the key is the
trouble. It goes by the vendor's own codes, and after them by the status: 401 is
`Refused`, 402 `NoCredit`, 429 `Busy`. A 403 alone says nothing.

So look up in the vendor's list of errors which status and code each of these has:

| What the vendor says | `KeyTrouble` |
|---|---|
| the key is wrong, revoked, expired or blocked | `Refused` |
| the account can't pay: no credit, an overdue bill, a spending limit | `NoCredit` |
| the account may not use this model, or the key may not do this | `NotAllowed` |
| the account was sent all it takes for now | `Busy` |

Where the status alone tells it wrong (a 429 for an account without credit, a
400 for a wrong key, HTTP 200 with a code of the vendor's), add an arm to
`by_its_code` with the quotes, and a line for each code to
`each_vendor_says_in_its_own_way_that_the_key_is_the_trouble`, with one of the
vendor's refusals of a *request* beside them, which says `None`. When in doubt say
nothing: a request that is refused for what it asks would go out, and may be
billed, once a key.

## How a dashboard key reaches your adapter

1. The Providers page renders one form per entry of `GET /v1/providers`
   (`provider_catalog()`): the name, its `modalities` (derived from
   `IMAGE_PROVIDERS`, `VIDEO_PROVIDERS` and `MODEL3D_PROVIDERS`), `auth_scheme`,
   `pool_field` and `fields`.
2. Saving the form posts `{"provider":"<p>","credentials":{"<pool_field>":[…entries]}}`
   to `POST /v1/orgs/{org_id}/provider-credentials`. The body is encrypted
   (AES-256-GCM, with a `secrets_key` required) and stored per org. Entries
   look like `{"key","weight","label"}` for `api_keys`, or
   `{"key_id","key_secret","region"?,"weight","label"}` for `credential_sets`.
   There is usually no single `api_key`.
3. At request time, `resolve_org_provider_credential` decrypts the entry and
   `ProviderCredentials::from_json` parses it. The registry's
   `*_provider_for_request(name, Some(creds))` then builds a **fresh** adapter
   from the registered global config (or a default one) via
   `with_credentials`. That keeps `api_base`, `model_mapping` and `options`
   but swaps the credentials, so BYO works even when the platform has no key
   for the vendor.
4. The background poller resolves the same credential for each in-flight row
   and builds the same fresh instance to poll. Video and 3D client polls
   reuse the instance that submitted the job (`VideoJob.provider`,
   `Model3dJob.provider`), so they carry the BYO key.
5. Platform keys come from `litegen.yaml` (`providers.<p>`) or env vars mapped
   in `VENDOR_VARIABLES`. A vendor's own variable beats the file,
   and a blank one counts as unset; a `LITEGEN__PROVIDERS__<P>__…` variable
   beats both (`docs/configuration.md`, "Which source wins").
   `init_from_config` skips a provider
   unless `credentials.any_present()` (the mock provider is exempt).

So for "it just works":

- the provider name is in the right `*_PROVIDERS` list(s), with a build arm;
- `provider_catalog()` describes the right fields (automatic for single-key
  vendors);
- `configure()` builds a pool from `api_keys` or `credential_sets`;
- `is_configured()` accepts a pool-only config;
- nothing in the adapter reads `config.api_key` directly without going
  through `creds()` or the pool. A pool-only BYO config has an empty
  `api_key`.

## Adding a scheme or a credential field

- **New scheme:** add an `AuthSpec` variant with `scheme_name()`,
  `required_fields()` and `is_satisfied_by()`, then its application (an arm in
  `apply`, or a signer module next to `sigv4.rs` and `tc3.rs`). Unit-test it
  against the vendor's own documented example (signature or token) so you
  aren't only checking your code against itself. Add a `provider_catalog()`
  arm and update `provider_catalog_covers_registry` if its assertions
  enumerate schemes.
- **A field beyond the scheme's**, such as an account or group id: the
  dashboard renders only the `fields` that `provider_catalog()` declares, and
  `from_json` puts unknown string keys in `extra`. Adding one is a core change
  (registry, dashboard form expectations, docs), so ask the user first.

## Tests that prove it just works

- **Adapter:** a wiremock test that configures only `api_keys` (no
  `api_key`) and asserts that the auth header carries the pooled key. For
  signing vendors, assert the header shape (`Authorization` with the
  algorithm token, the date header) using a fixed credential.
- **Adapter:** `is_configured()` is false on `new()` and true on a
  pool-only config.
- **Adapter:** the key check, with `key_check::testing::reads`
  ([testing.md](testing.md#adapter-test-idioms)).
- **Registry:**
  `<family>_provider_for_request("<p>", Some(ProviderCredentials::from_json(&json!({"api_keys":[{"key":"k"}]}))))`
  returns an instance that is configured. Mirror
  `byo_from_stored_json_builds_pooled_provider`, or
  `byo_signing_credential_pool_builds_configured_provider` for signing
  vendors. For a new family on an existing vendor, this proves the customer's
  existing key works for the new family.
- **Registry:** `provider_catalog_covers_registry` and
  `model3d_providers_const_matches_the_build_arms` pass, which proves every
  *listed* name builds. They don't catch a build arm missing from its
  `*_PROVIDERS` list, so check the lists by hand.
