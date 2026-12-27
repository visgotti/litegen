# LiteGen dashboard

The web app of a litegen gateway: a Playground, the providers' keys, API keys, budgets and spend, logs, people, and
the gateway's own settings. React, TypeScript and Vite. It calls the gateway through the TypeScript SDK
(`sdks/typescript`), and shows 3D results with `packages/3d-viewer`.

## Running it

```bash
(cd ../sdks/typescript && npm ci && npm run build)   # the dashboard reads the SDK's dist/
(cd ../packages/3d-viewer && npm ci)                 # what the viewer's types need
npm ci
VITE_PROXY_TARGET=http://localhost:4000 VITE_API_URL=http://localhost:5173 npm run dev   # beside a gateway on port 4000
npm run build        # types, then dist/
```

Build the SDK again after a change to it. A litegen started from the repository's root serves `dashboard/dist` itself, at
its own address (`LITEGEN_DASHBOARD_DIR` names another folder): one server, no Vite.

## How a page is written

Every page is made of the same few parts, so that all of them load, fail and ask alike:

- **It holds no rule of the server's.** What a person or an API key may do, whom they outrank, which values are allowed:
  the API says, and the page asks (`useCan`, `outranks`, the ranges in an answer). A refusal is shown in the server's words.
- **`PAGES` in `App.tsx` lists it**, with its name (the menu's, and the browser tab's) and what it takes: whoever may not
  open it isn't offered it. `Frame` draws the menu and the bar around it, and gives it the keyboard.
- **`useLoad` reads.** An answer counts only for the question it was asked for. A failure is a banner with Retry, never
  "there is nothing", and there is no form over data that could not be read.
- **`useAction` changes.** A second press does nothing while the first runs; a failure is one banner where it happened,
  brought into view (`useIntoView`).
- **`useConfirm` asks** before anything that can't be undone, naming what it is about and what is lost.
- **One mount per organization and application.** `App.tsx` starts every page afresh on a switch, so a page never
  handles one.
- **What it shows is in its address**, filters and an open panel included, so that a reload, a link and the way back show
  the same: `useListFilters` for a list the server narrows, `useInAddress` and `useNarrowed` for one that is all here.
- **A list is a `ListHead`, a `FilterBar`, a `Table` and a `Pager`.** The head reads it again, now or every few seconds
  (`useLive`), and takes it along as a CSV file. `Table` opens a row by a press anywhere on it and by the keyboard, and
  sorts a list that is all here. A column of long texts takes a `share` of the width and is cut there; what a small laptop
  has no room for is `wideOnly`, and what a phone has none for `phone: false`. `RequestTable` is every list of requests, and `TracePanel` one request in full.
- **A name stands where there is one, never an id alone.** The API's rows have both, of a key, a person, an application, an
  organization. The name leads to its page; the id goes into addresses, and is there to copy.
- **`src/reads.ts` reads the lists that are narrowed**, through the SDK's calls, by the names the filters have in the address.
- **Whoever runs a hosted gateway acts in no organization** and sees what all of them use: `useOrgs` says who that is, with
  the organizations by name. Such a page never shows what was asked for.
- **Nothing is read while nobody looks.** What is read again by itself (`useLoad`'s `again`) waits until the page is in view.
- **A sum is `Total` or `formatTotal`**, to the cent; one request's price is `formatCost`, to the last digit. How long
  something took is `tookText`, and when it was is `When`. `OverTime` draws requests and cost by the day or the hour.
- **`src/file-src.ts` shows stored files.** A private one is fetched with the sign-in, and the first link to a file stays, so
  that nothing starts over when a list is read again. `ResultLinks` stands under every picture and clip: open it, save it,
  copy its link.
- **`src/components/model-list.ts` is every list of models**: which it shows (the test models only where they run), what
  finds one, and how its price reads. `ModelUse` says why one can't be used here, and leads to what would change that.
- **The API's types and calls are the SDK's.** No page declares one of its own, or a fallback for what the API's document
  says is always sent.
- **`src/money.ts`, `src/numbers.ts`, `src/dates.ts` and `src/errors.ts`** format and read money, numbers, dates and errors.
- **`src/components/code-samples.ts` writes the code there is to copy**, with the address `useApiAddress` says: the one the
  gateway names as its own, or the page's where that one works on the gateway's own computer only.

What needs no React is a plain `.ts` file with a unit test beside it.

## Tests

```bash
npm run lint && npm test                                        # unit tests: src/**/*.test.ts
npx playwright test                                             # e2e/: one single-tenant gateway
npx playwright test --config playwright.multitenant.config.ts   # e2e-mt/: a hosted gateway, every role
npx playwright test --config playwright.access.config.ts        # e2e-access/: who may open a file, gateway settings
npx playwright test --config playwright.hooks.config.ts         # e2e-hooks/: a page on another origin
npm run build && npx playwright test --config playwright.served.config.ts   # e2e-served/: as litegen serves it itself
npm run test:stories                                            # e2e-stories/: the 3D stories
```

A vendor's key that is stored is shown to the vendor. No gateway of these suites reaches one: what it sends over HTTPS
goes nowhere (`NO_VENDOR` in `e2e/server.ts`). So a test that stores a key calls `vendorsSay(page)` (`e2e-mt/support.ts`)
first, which answers in the vendor's place, or has a stand-in on plain HTTP, as `e2e-served/served.spec.ts` does.

The suites start their own gateway: `litegen-core/target/release/litegen`, or the one `LITEGEN_E2E_BINARY` names.
[docs/ci.md](../docs/ci.md#running-a-jobs-steps-yourself) has the other variables.
