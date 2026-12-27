# Plans, designs and reports

What was thought, planned and found out while LiteGen was built. **These are records of the day they were written.** They
name files that have moved, tests that have other names and tasks that are long done, and nobody brings them up to date. For
how LiteGen works now, read [the documentation](../README.md) and the code.

## Kept up to date

| | |
|---|---|
| [3d-format-conversion.md](3d-format-conversion.md) | What the 3D converter does with each file format, how, and how that was proven. |
| [3d-provider-landscape.md](3d-provider-landscape.md) | What the 3D vendors make, and how their results become one shape. |
| [specs/2026-11-07-engine-boundary-design.md](specs/2026-11-07-engine-boundary-design.md) | Why part of the server's code may not know the rest. A test holds that line. |
| [research/](research/README.md) | What the file formats and the MCP clients really do, with sources. The code cites it. |

## Records

Built, unless it says otherwise. A design says why, its plan in which steps.

| Begun | What | Design | Plan | |
|---|---|---|---|---|
| 2026-05-28 | API keys with quotas, limits and scopes | | [plan](plans/2026-05-28-auth-multi-key.md) | |
| 2026-05-28 | The catalog: what each model takes, in YAML | [design](specs/2026-05-28-capability-registry-design.md) | [plan](plans/2026-05-28-capability-registry.md) | |
| 2026-05-28 | The dashboard's first pages | [design](specs/2026-05-28-dashboard-improvements-design.md) | | |
| 2026-05-28 | The SDKs | [design](specs/2026-05-28-litegen-sdks-design.md) | [plan](plans/2026-05-28-litegen-sdks.md) | |
| 2026-05-29 | Accounts, roles and sign-in | [design](specs/2026-05-29-users-roles-permissions-design.md) | [plan](plans/2026-05-29-users-roles-permissions.md) | |
| 2026-05-30 | `deploy.js` | [design](specs/2026-05-30-litegen-hosted-deploy-design.md) | | |
| 2026-05-30 | A dozen vendors more, and their ways to sign a request | [design](specs/2026-05-30-provider-expansion-design.md) | | |
| 2026-06-01 | The website's diagram | [design](specs/2026-06-01-infraflow-capability-packets-design.md) | [plan](plans/2026-06-01-infraflow-capability-packets.md) | |
| 2026-06-02 | The website's reference page | [design](specs/2026-06-02-reference-page-design.md) | | |
| 2026-06-03 | Hosting for many organizations | [design](specs/2026-06-03-multi-tenant-hosted-platform-design.md) | [first](plans/2026-06-03-multi-tenant-phase1.md), [second](plans/2026-06-03-multi-tenant-phase2-byo-keys.md) | Its third phase became [scaling](specs/2026-11-09-horizontal-scaling-design.md). The fourth, servers made automatically, was never built. |
| 2026-06-04 | A bucket of an application's own | [design](specs/2026-06-04-byo-app-storage-design.md) | [plan](plans/2026-06-04-byo-app-storage.md) | |
| 2026-06-04 | The Docker image | [design](specs/2026-06-04-docker-image-design.md) | [plan](plans/2026-06-04-docker-image.md) | The dashboard in it, and publishing it from a tag, came in December 2026. |
| 2026-06-09 | Several models side by side in the Playground | [design](specs/2026-06-09-multi-model-playground-design.md) | [plan](plans/2026-06-09-multi-model-playground.md) | |
| 2026-06-09 | Accepting an invitation with GitHub or Google | [design](specs/2026-06-09-oauth-invitation-accept-design.md) | [plan](plans/2026-06-09-oauth-invitation-accept.md) | |
| 2026-06-20 | The Providers page, and an organization's own vendor keys | [design](specs/2026-06-20-providers-page-design.md), [again](specs/2026-06-22-org-provider-keys-providers-page-design.md) | [plan](plans/2026-06-20-providers-page.md), [again](plans/2026-06-22-org-provider-keys.md) | |
| 2026-06-24 | Model routes | [design](specs/2026-06-24-provider-routing-strategies-design.md) | | |
| 2026-08-19 | 3D models | [design](specs/2026-08-19-3d-model-generation-design.md) | [plan](plans/2026-08-20-3d-model-generation.md) | |
| 2026-10-29 | What a game studio's tool needed: operations on 3D models, editing a part of a picture | | [needs](plans/2026-10-29-litegen-requirements.md), [more](plans/2026-10-30-litegen-3d-and-partial-edit-apis.md), [plan](plans/2026-10-30-litegen-pixelgenie-build.md) | |
| 2026-11-02 | The MCP server and its sign-in | [design](specs/2026-11-02-mcp-server-design.md) | [first](plans/2026-11-02-mcp-server.md), [second](plans/2026-11-02-mcp-oauth.md) | |
| 2026-11-02 | Settings that change while it runs | [design](specs/2026-11-02-gateway-settings-design.md) | [plan](plans/2026-11-02-gateway-settings.md) | |
| 2026-11-02 | Hooks | [design](specs/2026-11-02-generation-call-hooks-design.md) | [plan](plans/2026-11-02-generation-call-hooks.md) | |
| 2026-11-02 | Who may open stored files | [design](specs/2026-11-02-output-access-design.md) | [plan](plans/2026-11-02-output-access.md) | |
| 2026-11-02 | Gaps that were known, in five rounds | [first](specs/2026-11-02-known-gaps-round-1-design.md), [storage](specs/2026-11-03-storage-flexibility-design.md), [vendors' settings](specs/2026-11-03-provider-config-design.md), [delivery and prices](specs/2026-11-03-delivery-and-billing-design.md), [the rest](specs/2026-11-03-surfaces-and-leftovers-design.md) | [first](plans/2026-11-02-known-gaps-round-1.md), [storage](plans/2026-11-03-storage-flexibility.md), [vendors' settings](plans/2026-11-03-provider-config.md), [delivery and prices](plans/2026-11-03-delivery-and-billing.md), [the rest](plans/2026-11-03-surfaces-and-leftovers.md) | [What was decided on the way](2026-11-03-known-gaps-handover.md) |
| 2026-11-04 | Twelve gaps of the 3D converter | [overview](specs/2026-11-04-mesh-gaps-overview-design.md), and a design each beside it | [who did what](plans/2026-11-04-mesh-gaps-handoff.md), and a plan each beside it | Eleven were built by mid-November. FBX's animation layers and its text form ([design](specs/2026-11-04-mesh-fbx-layers-ascii-design.md)) followed. |
| 2026-11-05 | The converter as a library and a page | [design](specs/2026-11-05-3d-converter-packages-design.md) | [plan](plans/2026-11-05-3d-converter-packages.md) | [What was decided on the way](2026-11-05-3d-converter-handover.md) |
| 2026-11-06 | One 3D viewer for all | [design](specs/2026-11-06-shared-3d-preview-design.md) | [plan](plans/2026-11-06-shared-3d-preview.md) | |
| 2026-11-07 | The line between engine and server | [design](specs/2026-11-07-engine-boundary-design.md) | [plan](plans/2026-11-07-engine-boundary.md) | |
| 2026-11-08 | How bright a light is in Blender | [design](specs/2026-11-08-light-units-option-design.md) | [plan](plans/2026-11-08-light-units-option.md) | |
| 2026-11-09 | Several servers over one Redis | [design](specs/2026-11-09-horizontal-scaling-design.md) | [plan](plans/2026-11-09-horizontal-scaling.md) | |
| 2026-11-16 | Accounts in one place, and large files split | [design](specs/2026-11-16-accounts-and-structure-design.md) | [plan](plans/2026-11-16-structure-splits.md) | The files were split. The faults it names were mended by a smaller design than its own. |
| 2026-12-23 | Files from the caller's own machine | [design](specs/2026-12-23-uploads-design.md) | | |
| 2026-12-23 | Prices that follow the clip one sends | [design](specs/2026-12-23-source-priced-clips-design.md) | | |

## Reports

- **What vendors had changed**, read against the catalog: [2026-08-16](2026-08-16-provider-api-audit.md),
  [2026-09-11](2026-09-11-model-drift-decisions.md), [2026-10-12](2026-10-12-model-drift-decisions.md),
  [2026-11-09](2026-11-09-provider-audit.md). Since then it is looked at [every week](../../scripts/model-drift/README.md).
- **[param-mapping-matrix.md](param-mapping-matrix.md):** which vendor takes which parameter under which name.
- **[2026-10-12](2026-10-12-mesh-conversion-review.md):** a review of the 3D converter's code.
