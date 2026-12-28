# Accounts: who can sign in, and what they may do

People sign in to the dashboard with an account. Programs use
[API keys](management-api.md#key-scopes). This page is about people: the first
account, roles, invitations, GitHub and Google, forgotten passwords, and taking
somebody out again.

LiteGen sends no email. Whoever invites somebody, or resets a password, gets a
link and hands it over.

## The first account

Open the dashboard and sign up. The first account is the **Owner's**; after it,
sign-up is closed (`409 signup_closed`) and people come by
[invitation](#inviting-people). A gateway in [hosted mode](hosted.md) takes
sign-ups from anybody.

Until then, whoever gets there first becomes the Owner. So before others can
reach a new deployment, sign up yourself, or name the only address that may:

```bash
LITEGEN__OWNER_EMAIL=you@example.com     # or owner_email in the config file
```

- LiteGen warns at each start while there is no account, no such address, and
  others could reach the server ([what the warning means](RUNBOOK.md#startup-warning-whoever-signs-up-first-becomes-the-owner)).
- While no account exists, it refuses to start with a value that is no email
  address, since no sign-up could match it. A blank one counts as unset.
- Of two sign-ups at the same moment one wins, and the other gets the 409. One
  that fails part way leaves no account, so the next can be the first.
- `GET /v1/auth/config`, which needs no credential, says `signup_open: true`
  while the first sign-up is still to come, and the deployment's `mode`.

**The master key** (`LITEGEN__MASTER_KEY`) needs no account. Sent as
`Authorization: Bearer …`, or typed in under "Use an API key" on the sign-in
page, it may do nearly everything. Use it to set things up, in scripts, and when
nobody can sign in.

## Roles

A person has one role in each organization they belong to. (A single-tenant
deployment has one organization of its own.)

| Role | May |
|---|---|
| **Owner** | Everything, handing the organization over included. There is one. |
| **Admin** | Everything but deleting the organization, handing it over, inviting Admins, and changing, removing, deactivating or resetting the Owner and other Admins. |
| **Member** | Generate, and see their own requests and results. Make and manage API keys of their own, but not [loosen what somebody else set](management-api.md#limits-that-somebody-else-set) of one. |
| **Viewer** | Read: their own keys and requests, and the organization's settings. Not generate, not ask for a price, not change anything. |

- Owners and Admins alone change an application's settings, budgets and limits,
  the models it may use, where its files are kept and who may open them, and the
  organization's vendor keys. Members and Viewers can read these.
- An API key acts for the person who made it, and reads what they may: a Member's
  key, that Member's requests and results and nobody else's
  ([whose requests a key reads](management-api.md#whose-requests-a-key-reads)).
  While they are a Viewer, their keys keep `read` and lose `generate` and `admin`
  ([when somebody leaves](RUNBOOK.md#a-key-stopped-working-after-someone-left)).
- `GET /v1/auth/me` lists the organizations you belong to, with your role in
  each, the `permissions` it gives you there, worked out as the server checks
  every request, and `outranks`, the roles you may change, remove or invite to.
  So a client can offer only what will work. What you may do in an organization
  is your role there, not `user.role`. The permissions over the deployment itself
  (`system:config`, `cache:clear`, `user:read:any`, `user:write:any`,
  `user:delete:any`, `system:transfer_owner`) are listed only for the default
  organization of a single-tenant deployment. In hosted mode they are the master
  key's alone.

### Who may act on whom

One rule covers every change to another person: **you act only on people below
you, and give no role as high as your own.**

| | The Owner | An Admin | The master key |
|---|---|---|---|
| Invites | Admins, Members, Viewers | Members, Viewers | Admins, Members, Viewers |
| Changes the role of | the same, to any of these | the same, to either | everybody but the Owner |
| Removes, deactivates, brings back | the same | the same | everybody but the Owner |
| Changes the address of | the same | the same | everybody |
| Makes a reset link for | the same, if they are above them in every organization the person belongs to | the same, on the same condition | everybody |

- Nobody changes their own role, or deactivates their own account this way.
- Anybody but the Owner may leave an organization, by removing themselves.
- The Owner hands the organization over instead, to an active member:
  **Make owner** beside their name under Members, or
  `POST /v1/orgs/{id}/transfer-owner`. The old Owner becomes an Admin.
- In hosted mode each organization has its own Owner, and no account is the
  deployment's. So there the master key may deactivate any account, and
  `POST /v1/users/transfer-owner` is refused (`400 transfer_owner_per_org`).
- If somebody else changes the same person at the same moment, LiteGen judges
  again by the new role. After three such tries it answers `409
  changed_meanwhile`, with nothing changed.
- Every change is in the audit log, with the role before and after it.

| To | Call |
|---|---|
| change a role | `PATCH /v1/orgs/{id}/members/{user_id}` with a `role`, or `PATCH /v1/users/{id}` in single-tenant mode |
| remove from an organization | `DELETE /v1/orgs/{id}/members/{user_id}` |
| deactivate an account | `PATCH /v1/users/{id}` with `"is_active": false`, or `DELETE /v1/users/{id}` |
| bring it back | `PATCH /v1/users/{id}` with `"is_active": true` |
| correct an [address](#changing-an-address) | `PATCH /v1/users/{id}` with an `email` |

What each is answered when it isn't allowed: `403 forbidden_permission`. In
`PATCH /v1/users/{id}` every check comes before the first change, so a refused
request changes nothing.

### Taking somebody out

**Removing** somebody ends what they may do in that organization. Their account
stays, and so do the other organizations they belong to. The API keys they made
there stop working, and work again if they come back.

**Deactivating** an account ends everything at once, in every organization: its
sessions, the apps it signed in to (MCP clients) and their unused codes, its
unused reset links and the ones it issued, and the invitations it sent that
nobody has accepted. Its API keys stop working while it is deactivated. It can be
done again to an account that is deactivated already.

If somebody else may have had hold of the account, revoke its API keys too:
[the runbook](RUNBOOK.md#forgot-password-emails-not-sending) goes through it step
by step.

## Inviting people

On the dashboard: **Members → Invite member**, an address and a role, with what
the role may do beside it. You get a link, `https://your-litegen/invite/<token>`,
and send it yourself. It is shown this once: LiteGen keeps only a hash of it. For
a lost one, revoke the invitation and invite again.

The link begins with the address you have the dashboard open at. On the server
itself, at `localhost`, that one leads nobody else there, so the link begins with
[`LITEGEN__SERVER__PUBLIC_BASE_URL`](configuration.md#every-variable) instead.
Where that isn't set, the dialog says that the link opens on this computer only.
Reset links are made the same way.

Whoever opens it is told what they would join, and who asks them to, and sets a
password, or goes on with GitHub or Google where those are
[set up](#signing-in-with-github-or-google). Somebody who has an account here
already signs in as always, and joins with it. The link works once, for 7 days.

| By API | |
|---|---|
| `POST /v1/orgs/{id}/members` | Invites to that organization. `POST /v1/users` invites to the one you act in. The answer has the `token`, and `invite_url` where `server.public_base_url` is set (else null: build it from the token). |
| `GET /v1/orgs/{id}/invitations` | The invitations nobody has accepted yet, newest first, without their tokens. |
| `DELETE /v1/orgs/{id}/invitations/{invitation_id}` | Revokes one: its link stops working. `409 invitation_accepted` for one that was accepted already: remove the member instead. |
| `POST /v1/auth/invitations/{token}/accept` | Accepts, with a new password. |
| `POST /v1/account/invitations/{token}/accept` | Accepts, for somebody who is signed in. It asks for no password and answers the organization they joined. |

- **An API key can't invite.** An Owner or Admin can, signed in, or the master key.
- **Accepting checks the invitation again.** Whoever sent it has to be active still,
  and still allowed to invite to that role. Otherwise it is refused, `400
  invitation_revoked`, and changes nothing: ask for a new one. The master key's
  invitations always count.
- **It is used up in the same step** that makes the account and the membership. Of
  an acceptance and a revocation at the same moment, one wins.
- **Some changes revoke invitations by themselves**, those the person sent: when
  they are removed (`member_removed`), get a role that can't invite
  (`inviter_role_changed`), are deactivated (`inviter_deactivated`) or set a new
  password by a reset link (`inviter_reset`). The audit log has each as
  `invitation.revoke`, with that `reason`.

## Signing in with GitHub or Google

Make an OAuth app at GitHub, a client at Google, or both, and give LiteGen what
they hand out. Restart it after a change.

```bash
LITEGEN__OAUTH__GITHUB__CLIENT_ID=...
LITEGEN__OAUTH__GITHUB__CLIENT_SECRET=...
LITEGEN__OAUTH__GOOGLE__CLIENT_ID=...
LITEGEN__OAUTH__GOOGLE__CLIENT_SECRET=...
LITEGEN__OAUTH__CALLBACK_BASE=https://litegen.example.com
```

`CALLBACK_BASE` is where the API is reached from outside, with the prefix a proxy
serves it under, if there is one (`https://app.example.com/api`). Register one
address with both, as the "authorization callback URL" at GitHub and an
"authorized redirect URI" at Google: `<CALLBACK_BASE>/auth/redirect`.

**Who gets in.** An account signs in with the providers that are connected to it.
The same email address alone never connects one:

- **Somebody new** gets a connected account by accepting an invitation with GitHub
  or Google. In hosted mode a first sign-in makes one too, with an organization of
  its own.
- **Somebody with an account**, a password one or one made with the other
  provider, signs in as always, and then connects it: **Account → Connect
  GitHub** or **Connect Google** (`POST /v1/account/connections/{provider}`). The
  address there must be the account's own.
- **Taking one off** (`DELETE /v1/account/connections/{provider}`) also ends your
  other sign-ins, since whoever holds that GitHub or Google account may have made
  one. The last way you have to sign in stays connected.

Until December 2026 LiteGen connected a second provider by itself when both had
the same address, so whoever got hold of somebody's GitHub account got into the
one they had made with Google. Accounts connected to both still sign in with
either.

A sign-in that fails goes back to the sign-in page, which says why
(`/login?error=<code>`: [all of them](errors.md#signing-in-and-what-a-caller-may-do)). For
GitHub or Google alone, turn passwords off: `LITEGEN__AUTH__ALLOW_PASSWORD=false`.

## Passwords

**You know yours:** change it under **Account** (`PATCH /v1/account`, which asks
for the current one). That ends your other sessions, the apps you signed in to,
and the reset links you issued or that were made for you. The session you do it
from goes on, and so do the invitations you sent. If you change it because somebody else was in, look through
those under **Members**, and revoke what you didn't send.

**You forgot it:** ask an Owner or Admin, or whoever has the master key, for a
reset link. On the dashboard that is **Reset password** beside the person under
Members or Users; by API, `POST /v1/users/{id}/password-reset` (agents on MCP
don't get this one). The answer has a `token` and, where `server.public_base_url` is set, the `reset_url` of the page that takes
it, shown this once. Send it on. It sets a new password once, within the hour
(`POST /v1/auth/password-reset/confirm`).

- **Who may issue one** is in the [table above](#who-may-act-on-whom): a link takes
  the whole account over. So only the master key makes one for an Owner, and nobody
  makes one for themselves.
- **For a deactivated account** it takes somebody who may bring it back: a person
  above it in single-tenant mode, or the master key. Setting the password then
  brings it back. Deactivating voids the links from before it.
- **A new link voids the older ones** of that account, and so does any change to its
  role, its memberships, its ownership, its password or its address.
- **Setting the password** ends the account's sessions, the apps it signed in to and
  their unused codes, the links it issued, and the invitations it sent. If any of
  that fails nothing changes, and the link still works. Its API keys go on working:
  revoke them if somebody else may have them.
- **Whoever issued the link must still be allowed to** when it is used: `400
  invalid_token` otherwise, with nothing changed.
- Each link and each password it set is in the audit log, under every organization
  the account belongs to (`user.password_reset_link`, `user.password_reset`).

"Forgot password?" on the sign-in page says whom to ask. On a gateway of one
organization it also says how its Owner gets back in alone: sign in with the
master key, under "Use an API key", and press **Reset password** beside your own
name under Users.

The API's `POST /v1/auth/password-reset/request` sends, stores and reveals
nothing. It answers `{"ok": true}` whether or not there is such an account.

**A sign-in still under way** when a password is reset or changed, or an account
is deactivated, doesn't slip through. Each account counts such changes (its
sign-in epoch), a session or an app's approval belongs to the count it began
under, and it ends when the count moves on. A link or an invitation that was being
sent from such a session isn't stored either (`401 sign_in_ended`).

## Changing an address

The address of an account is what its owner signs in with, and what the audit log
calls them.

- **Your own:** `PATCH /v1/account` with the new `email` and your
  `current_password` (and a `new_password`, if that changes too). An account that
  signs in with GitHub or Google alone has no password to confirm it with
  (`400 no_password_set`): somebody above you changes it, or gives you a reset
  link, which sets a password.
- **Somebody else's:** `PATCH /v1/users/{id}` with the `email`. In single-tenant
  mode that is for an Owner or Admin above the person, and the master key; in
  hosted mode for the master key alone.

LiteGen sends no email, so it can't check that somebody reads the new address:
type it with care. One that another account has is refused (`409 email_taken`).
The account's other sign-ins end with the change, as they do with a new password,
and so do the unused reset links for it. Its role, its API keys and its
organizations stay. The audit log keeps both addresses (`account.change_email`,
`user.update`).

GitHub and Google sign-ins go on: they belong to the person's account there, and
not to an address. For the same reason nobody gets into an account by having its
new address at GitHub or Google.

## Sessions

Signing in sets two cookies:

| Cookie | |
|---|---|
| `litegen_session` | The session itself. Scripts can't read it, and it isn't sent along from other sites (`HttpOnly`, `SameSite=Lax`). |
| `litegen_csrf` | A token the dashboard sends back as `X-CSRF-Token` with every change. |

A session ends six to seven days after its last request: one in use is renewed
once a day. `GET /v1/account/sessions` lists yours, with the address and the
browser each signed in from, and `current` on the one that asks. `DELETE
/v1/account/sessions/{id}` ends one. LiteGen keeps only a hash of each session's
token, so a copy of the database holds none that works.

Browsers keep these cookies over HTTPS only, except on your own computer:
[signing in over plain HTTP](configuration.md#signing-in-over-plain-http).

Somebody who belongs to several organizations and applications picks one in the
bar at the top. The dashboard names it with each request, as `X-Litegen-Org-Id`
and `X-Litegen-App-Id`, and LiteGen checks that they belong to it.

## Accounts and API keys

An account is for a person, a key for a program, and both work side by side:

- **An API key** carries [scopes](management-api.md#key-scopes) (`generate`,
  `read`, `admin`), a budget and limits. Send it as `Authorization: Bearer <key>`.
- **A session** has what the person's role allows.
- A route about a person (`/v1/auth/me`, `/v1/account`, `/v1/orgs`) answers a key
  `403 session_required`: the key is good, but it stands for nobody.
- So does whatever changes who belongs to what: an organization and its people,
  applications and vendor keys (`/v1/orgs/{id}…`, `/v1/apps/{app_id}…`), the
  accounts (`/v1/users…`) and the apps somebody has connected. The master key may
  call these too. Their limits are the exception, which a key with the `admin`
  scope manages.

## Which email addresses are taken

One `@`, a name before it, a domain with a dot after it, at most 254 characters,
without blanks or characters nobody can see. Letters that only look like another
(fullwidth or styled ones, ligatures) are refused too. Sign-up and invitations
answer anything else with `400 invalid_email`. A letter from another script among
Latin ones, such as a Cyrillic `а`, isn't noticed. Accounts from before 2026-11-15
keep the address they have.
