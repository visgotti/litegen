# Hosting LiteGen for many organizations

A LiteGen gateway runs in one of two modes:

```bash
LITEGEN__MODE=single_tenant   # the default: one team, whose people come by invitation
LITEGEN__MODE=hosted          # a service: anybody signs up and gets an organization of their own
```

This page is about the second. What an organization is made of (applications,
keys, vendor keys, buckets) is the same in both, so
[that part](#how-it-is-organized) holds for a single team as well.

## What changes in hosted mode

- **Anybody signs up.** Each new person gets an organization of their own, with
  one application in it, and is its Owner. `LITEGEN__OWNER_EMAIL` has no part in
  it. To let people in by GitHub or Google alone, see
  [accounts](accounts.md#signing-in-with-github-or-google).
- **The master key runs the gateway and belongs to no organization.** It changes
  models, vendor keys, routes, settings and what each organization may use. It
  can't generate, ask for a price or convert a file (`403 no_active_org`): sign in,
  or use an organization's key, for that. A customer's requests stay theirs:
  what it can read of them is on
  [management-api.md](management-api.md#spend) and
  [accounts.md](accounts.md#who-may-act-on-whom). Signed in with it, the
  dashboard starts on what each organization spends. By application, key, person or
  end user, each row says whose it is, and leads to that organization's alone. Logs
  has their requests, and finds one by the id that a customer writes in with.
- **Every request needs a key or a sign-in.** Without one the answer is 401. The
  open door that a single-tenant server has on your own machine isn't there.
- **Set `LITEGEN__SECRETS_KEY`**: base64 of 32 random bytes (`openssl rand -base64
  32`). Organizations store vendor keys and buckets of their own, and without it
  none can be saved.
- **Somebody without an organization** (they deleted their only one, left it, or
  were taken out of it) still has their account: they can change their password,
  sign out, make a new organization and accept an invitation. Whatever acts in an
  organization answers them 403 (`no_active_org`).

## Before anybody can sign up: what may they spend?

An organization that has no key of its own for a vendor generates on **yours**, and
its own limits are its Owner's to change. What holds it is what you set as the
operator. Do it before you open the door:

```bash
# Every organization may use vendor keys of its own only, from the first start
# (or default_org_max_budget_usd: 0 in litegen.yaml)
export LITEGEN__DEFAULT_ORG_MAX_BUDGET_USD=0

# While it runs, the same: it takes the place of the one above
curl -X PUT http://localhost:4000/v1/admin/settings -H "Authorization: Bearer $LITEGEN__MASTER_KEY" \
  -H "Content-Type: application/json" -d '{"default_org_max_budget_usd": 0}'

# But this one may spend $50 a month on yours
curl -X PUT http://localhost:4000/v1/admin/orgs/$ORG_ID/limits -H "Authorization: Bearer $LITEGEN__MASTER_KEY" \
  -H "Content-Type: application/json" -d '{"max_budget_usd": 50, "budget_duration": "1mo"}'
```

- On the dashboard: Gateway → Settings for the default, Gateway → Organizations for
  one of them.
- The default holds for every organization you set no limits for. A `PUT` of the
  settings replaces the others it isn't sent, so send those along; the default
  itself stays until a `PUT` says otherwise.
- While a gateway in hosted mode has vendor keys, takes sign-ups and has no such
  default, its log says so at each start, and after each save that leaves it so.

What the budget counts, and what else you can hold an organization to:
[what the operator lets an organization use](management-api.md#what-the-operator-lets-an-organization-use).

## When one of them has to stop

One that abuses the gateway, doesn't pay or had its keys stolen can be suspended:
its keys and its people still read and download what they have, and nothing new is
made until you resume it.

```bash
curl -X POST http://localhost:4000/v1/admin/orgs/$ORG_ID/suspend -H "Authorization: Bearer $LITEGEN__MASTER_KEY" \
  -H "Content-Type: application/json" -d '{"reason": "The invoice of November is open"}'
curl -X POST http://localhost:4000/v1/admin/orgs/$ORG_ID/resume -H "Authorization: Bearer $LITEGEN__MASTER_KEY"
```

On the dashboard: Gateway → Organizations, which finds one by its name or its id
and says what each of them used in the last 30 days. They read your reason where they are refused, so write it to
them ([the whole of it](management-api.md#suspending-an-organization)).

## What each of them cost

With the master key, `GET /v1/spend/report?group_by=org` adds up what each organization was
charged, and `&from=2026-11-01&to=2026-11-30` one month of it
([spend](management-api.md#spend)).

An Owner can delete an application, or the whole organization, before you write the bill.
What was asked for goes then, with what came of it and who asked. What it cost stays, added
up by day, model, provider, medium and status, in your reports and in the organization's own
([how it is shown](management-api.md#what-stays-of-a-deleted-application)). A deleted
organization is in yours by its id: its name is in the audit log, in the entry of the delete
(`org.delete`).

## How it is organized

```
person ──< membership, with a role >── organization ──< application ──< API key
```

- A **person** belongs to one or more **organizations**, with a
  [role](accounts.md#roles) in each: Owner, Admin, Member or Viewer.
- An **organization** has one or more **applications**, and the vendor keys that all
  of them use.
- An **application** has its **API keys**, a budget of its own if you like, and says
  where its files are kept and who may open them.

A single-tenant deployment runs on one organization and one application, which can't
be deleted (`409 cannot_delete_default_org`, `cannot_delete_default_app`).

## An organization's own vendor keys

Each organization can store its own key for a vendor, one per vendor, encrypted
(AES-256-GCM). Every application of it uses them, and its requests are billed there
rather than to you.

- **On the dashboard:** Providers.
- **By API** (`provider_cred:write`, an Owner's or Admin's):
  `POST /v1/orgs/{org_id}/provider-credentials` with, for example,
  `{"provider": "openai", "credentials": {"api_key": "sk-..."}}`. The name is the
  provider's own, as `GET /v1/providers` has it: another is `404
  provider_not_found`. Credentials the vendor can't be called with, a region it
  doesn't have included, are `400 credentials_incomplete`.
- **What a vendor needs beside its key** (Bedrock's bucket for videos, Alibaba's
  region and workspace) goes next to it. `GET /v1/providers` lists it under
  `settings` ([which models need what](provider-config.md#what-a-model-needs-beside-the-key)).
- **Whether it works** the vendor says: `POST
  /v1/orgs/{org_id}/provider-credentials/{provider}/check` asks it, at no cost
  ([what the answers mean](provider-config.md#checking-a-key)).
- **Storing one again replaces it**, those settings included. `GET` on the same
  path lists them without their secrets, and `DELETE
  /v1/orgs/{org_id}/provider-credentials/{provider}` removes one.
- Without a secrets key on the server the `POST` answers `400
  secrets_key_missing`.

**Which key a request runs on:** the organization's own, else the gateway's. With
neither, it is refused: `400 provider_not_configured`. On the gateway's key, the
request also has to fit what the operator lets the organization spend there (`402
budget_exceeded` otherwise). A price is quoted by the same rule, and asks for no
budget. On a [model route](gateway-settings.md#model-routes) each deployment is
looked at this way. A key that is stored and can't be read or decrypted is a `500`:
LiteGen never takes the gateway's key in its place without a word. When a vendor turns the
organization's own key down, the error says that it was that one: `The request ran on the key saved
under Providers (…a1b2)`. You hear nothing of it: no alert, no word in `GET /health`, and your
log doesn't name the key. An organization can
store several keys for one vendor: one that is refused, out of credit or busy then
fails no request that another of them can serve
([how](provider-config.md#api_key-api_keys)).

**A job stays on the account it began on.** A vendor knows a video, a 3D model or a
late image only under the key that made it, so LiteGen notes with the job whether that
was the organization's own or the gateway's. The note is for LiteGen alone: no answer has it.

- One that began on the gateway's key stays there, even after the organization has
  stored a key of its own.
- One that began on the organization's key is never asked about on the gateway's. While
  that key can't be read, or after it was removed, LiteGen leaves the job alone and
  tries again about once a minute. It warns in the log at the first try, and then at
  each ten minutes of the job's age. A key stored again in time lets the job finish.
  After 2 hours the job fails, is refunded and says why. Cancelling it meanwhile
  answers `vendor_cancelled: false` and leaves the vendor's job running.
- An older row that names no account uses the organization's key if it has one, else the
  gateway's. One that is less than a minute old waits that minute.

## An application's own bucket

By default the files LiteGen keeps go to the gateway's store. An application can keep
them in a bucket of its own: Organization → Storage on the dashboard, or
`PUT /v1/apps/{app_id}/storage`
([its fields, and how LiteGen signs in to it](storage-access.md#your-apps-own-bucket)).
