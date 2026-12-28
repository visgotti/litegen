import { describe, expect, expectTypeOf, it } from "vitest";
import {
  LiteGenClient,
  type GetLogsOptions,
  type GetStatsOptions,
  type KeyIdentity,
  type ListAdminModelsOptions,
  type ListAuditLogOptions,
  type ListGenerationsOptions,
  type ListKeysOptions,
  type ListModelsOptions,
  type operations,
  type SpendFilterOptions,
  type StoredKeyCheck,
} from "../src";
import { json, scripted } from "./scripted";

/** A client, and the last request it made in words. */
function recording(reply: unknown = { data: [], total: 0, page: 1, per_page: 50, total_pages: 0 }) {
  const { fetch, sent } = scripted(() => json(reply));
  const last = () => {
    const { method, path, body } = sent.at(-1)!;
    const url = new URL(path, "http://gw");
    return { asked: `${method} ${url.pathname}`, path, query: Object.fromEntries(url.searchParams), body };
  };
  return { client: new LiteGenClient({ baseUrl: "http://gw", fetch }), last };
}

describe("a list narrowed to what one is looking for", () => {
  const WHOSE = { key_id: "k1", end_user: "alice", from: "2026-12-01", to: "2026-12-31", org_id: "o1", media_type: "image" as const, model: "m", status: "failed" };
  const cases: Array<[string, (c: LiteGenClient) => PromiseLike<unknown>, string, Record<string, string>]> = [
    ["logs.list", (c) => c.logs.list({ ...WHOSE, id: "litegen-img-1", user_id: "u1", tag: "a", per_page: 10 }), "GET /v1/logs", { ...WHOSE, id: "litegen-img-1", user_id: "u1", tag: "a", page: "1", per_page: "10" }],
    ["logs.exportCsv", (c) => c.logs.exportCsv({ ...WHOSE, user_id: "u1", tag: "a" }), "GET /v1/logs", { ...WHOSE, user_id: "u1", tag: "a", format: "csv" }],
    ["logs.get", (c) => c.logs.get("l1", { org_id: "o1" }), "GET /v1/logs/l1", { org_id: "o1" }],
    ["generations.list", (c) => c.generations.list({ ...WHOSE, status: "failed", user_id: "u1", tag: "a", per_page: 10 }), "GET /v1/generations", { ...WHOSE, user_id: "u1", tag: "a", page: "1", per_page: "10" }],
    ["stats.get", (c) => c.stats.get({ days: 7, org_id: "o1" }), "GET /v1/stats", { days: "7", org_id: "o1" }],
    ["spend.logs", (c) => c.spend.logs({ status: "failed", id: "litegen-img-1", orgId: "o1" }), "GET /v1/spend/logs", { status: "failed", id: "litegen-img-1", org_id: "o1", page: "1" }],
    ["spend.report", (c) => c.spend.report({ status: "failed", groupBy: "key" }), "GET /v1/spend/report", { status: "failed", group_by: "key" }],
    ["audit.list", (c) => c.audit.list({ actor: "ann@example.com", target_id: "k1" }), "GET /v1/audit", { actor: "ann@example.com", target_id: "k1", page: "1", per_page: "50" }],
    ["audit.exportCsv", (c) => c.audit.exportCsv({ actor: "k2", target_id: "k1" }), "GET /v1/audit", { actor: "k2", target_id: "k1", format: "csv" }],
    ["keys.list", (c) => c.keys.list({ q: "shop", status: "blocked" }), "GET /v1/keys", { q: "shop", status: "blocked" }],
    ["models.list", (c) => c.models.list({ supports: ["transparent_background", "image_to_image"], task: "generate" }), "GET /v1/models", { supports: "transparent_background,image_to_image", task: "generate" }],
    ["models.list by one thing", (c) => c.models.list({ supports: "image_to_image" }), "GET /v1/models", { supports: "image_to_image" }],
    ["admin.models.list", (c) => c.admin.models.list({ provider: "fal", media_type: "video", source: "runtime", disabled: false }), "GET /v1/admin/models", { provider: "fal", media_type: "video", source: "runtime", disabled: "false" }],
  ];
  it.each(cases)("%s", async (_name, call, asked, query) => {
    const { client, last } = recording();
    await call(client);
    expect(last()).toMatchObject({ asked, query });
    expect(Object.keys(last().query).sort()).toEqual(Object.keys(query).sort());
  });

  it("or not at all, with nothing but a signal as before", async () => {
    const { client, last } = recording();
    const { signal } = new AbortController();
    const lists: Array<[() => PromiseLike<unknown>, string]> = [
      [() => client.keys.list(signal), "/v1/keys"], [() => client.keys.list(), "/v1/keys"],
      [() => client.admin.models.list(signal), "/v1/admin/models"], [() => client.admin.models.list(), "/v1/admin/models"],
      [() => client.models.list(signal), "/v1/models"], [() => client.logs.get("l1", signal), "/v1/logs/l1"],
      [() => client.stats.get(), "/v1/stats"], [() => client.spend.report(), "/v1/spend/report"], [() => client.endUsers.get("e1"), "/v1/end-users/e1"],
    ];
    for (const [ask, path] of lists) {
      await ask();
      expect(last().path).toBe(path);
    }
  });
});

type Query<Operation extends keyof operations> = NonNullable<operations[Operation]["parameters"]["query"]>;
/** What the document lets a list be narrowed by: not which page, in which form, or how a report is grouped. */
type Documented<Operation extends keyof operations> = [Query<Operation>] extends [never]
  ? never
  : Exclude<keyof Query<Operation>, "page" | "per_page" | "format" | "group_by">;
type CamelCase<Name> = Name extends `${infer Begin}_${infer Rest}` ? `${Begin}${Capitalize<CamelCase<Rest>>}` : Name;

it("a list is narrowed by all that the document has for it", () => {
  // The type check says so.
  expectTypeOf<Exclude<Documented<"get_logs_filtered">, keyof GetLogsOptions>>().toBeNever();
  expectTypeOf<Exclude<Documented<"list_generations">, keyof ListGenerationsOptions>>().toBeNever();
  expectTypeOf<Exclude<Documented<"list_audit">, keyof ListAuditLogOptions>>().toBeNever();
  expectTypeOf<Exclude<Documented<"list_api_keys">, keyof ListKeysOptions>>().toBeNever();
  expectTypeOf<Exclude<Documented<"list_models">, keyof ListModelsOptions>>().toBeNever();
  expectTypeOf<Exclude<Documented<"admin_list_models">, keyof ListAdminModelsOptions>>().toBeNever();
  expectTypeOf<Exclude<Documented<"get_stats">, keyof GetStatsOptions>>().toBeNever();
  expectTypeOf<Exclude<CamelCase<Documented<"spend_report">>, keyof SpendFilterOptions>>().toBeNever();
});

describe("a key", () => {
  it("is made with its scopes as a list and its budget in the same call", async () => {
    const { client, last } = recording({ id: "k1", key: "sk_live_1" });
    await client.keys.create({ name: "shop", scopes: ["generate", "read"], limits: { max_budget_usd: 20, budget_duration: "1mo" } });
    expect(last()).toMatchObject({ asked: "POST /v1/keys", body: { name: "shop", scopes: ["generate", "read"], limits: { max_budget_usd: 20, budget_duration: "1mo" } } });
    await client.keys.patch("k1", { scopes: ["read"] });
    expect(last().body).toEqual({ scopes: ["read"] });
  });

  it("is told who it is", async () => {
    const me: KeyIdentity = { id: "k1", name: "shop", scopes: ["generate"], org: { id: "o1", name: "Ann's" }, app: { id: "a1", name: null }, permissions: ["generation:create"], operator: false };
    const { client, last } = recording(me);
    expect(await client.keys.current()).toEqual(me);
    expect(last().asked).toBe("GET /v1/auth/key");
    expectTypeOf(client.keys.current).returns.resolves.toEqualTypeOf<KeyIdentity>();
  });
});

describe("a kept file", () => {
  it("comes whole, or small for the row of a list", async () => {
    const { client, last } = recording();
    const { signal } = new AbortController();
    await client.generations.downloadAsset("g1", 1, signal);
    expect(last().path).toBe("/v1/generations/g1/assets/1");
    await client.generations.downloadThumbnail("g1", 1, signal);
    expect(last().path).toBe("/v1/generations/g1/assets/1?thumbnail=true");
  });
});

describe("an account", () => {
  it("moves to another address", async () => {
    const { client, last } = recording({ id: "u1" });
    await client.account.patch({ current_password: "old", email: "ann@example.com" });
    expect(last()).toMatchObject({ asked: "PATCH /v1/account", body: { current_password: "old", email: "ann@example.com" } });
  });
});

describe("the gateway's operator", () => {
  it("asks a vendor about a key that is stored", async () => {
    const said: StoredKeyCheck = { vendor: { verdict: "refused", message: "Incorrect API key", no_credit: false } };
    const { client, last } = recording(said);
    expect(await client.admin.providers.check("openai")).toEqual(said);
    expect(last().asked).toBe("POST /v1/admin/providers/openai/check");
    expect(await client.orgs.providerCredentials.check("o/1", "fal")).toEqual(said);
    expect(last().asked).toBe("POST /v1/orgs/o%2F1/provider-credentials/fal/check");
  });

  it("sends a test alert, and hears what became of it", async () => {
    const { client, last } = recording({ delivered: false, status_code: 410, error: "gone" });
    expect(await client.admin.testAlert()).toEqual({ delivered: false, status_code: 410, error: "gone" });
    expect(last().asked).toBe("POST /v1/admin/alerts/test");
  });

  it("stops an organization and lets it go on", async () => {
    const { client, last } = recording({ id: "o1" });
    await client.admin.orgs.suspend("o1", { reason: "unpaid" });
    expect(last()).toMatchObject({ asked: "POST /v1/admin/orgs/o1/suspend", body: { reason: "unpaid" } });
    await client.admin.orgs.suspend("o1");
    expect(last().body).toEqual({});
    await client.admin.orgs.resume("o1");
    expect(last().asked).toBe("POST /v1/admin/orgs/o1/resume");
  });
});
