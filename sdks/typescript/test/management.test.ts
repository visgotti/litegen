import { readFile } from "node:fs/promises";
import { describe, it, expect, expectTypeOf, vi } from "vitest";
import {
  LiteGenClient,
  RoutingStrategy,
  type AuditLogEntry,
  type WebhookDelivery,
  type WebhookDeliveryState,
  type GatewaySettings,
  type GatewaySettingsView,
  type InviteResponse,
  type PasswordResetLink,
  type PatchKeyBody,
  type ImportProviderKeysRequest,
  type ImportProviderKeysResponse,
  type OrgCapView,
  type PatchProviderConfigRequest,
  type PendingInvitation,
  type ProviderConfigView,
} from "../src";

interface Captured {
  url: string;
  method: string;
  body: unknown;
}

/** A client whose fetch records every request and answers with `reply`. */
function recordingClient(reply: unknown = {}) {
  const calls: Captured[] = [];
  const fetchImpl = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    calls.push({
      url: typeof input === "string" ? input : input.toString(),
      method: init?.method ?? "GET",
      body: init?.body ? JSON.parse(init.body as string) : undefined,
    });
    return new Response(JSON.stringify(reply), { status: 200, headers: { "Content-Type": "application/json" } });
  }) as unknown as typeof fetch;
  const client = new LiteGenClient({ baseUrl: "http://gw", fetch: fetchImpl });
  const last = () => {
    const c = calls[calls.length - 1]!;
    const u = new URL(c.url);
    return { method: c.method, path: u.pathname, query: Object.fromEntries(u.searchParams), body: c.body };
  };
  return { client, calls, last };
}

const limits = { max_budget_usd: 10, budget_duration: "30d" as string | null };

describe("what the operator lets each organization use", () => {
  it("lists every organization a page at a time, as long as the server's unless told", async () => {
    const { client, last } = recordingClient({ data: [], total: 0, page: 1, per_page: 500, total_pages: 0 });
    await client.admin.orgLimits.listPage({ page: 2 });
    expect(last()).toEqual({ method: "GET", path: "/v1/admin/orgs/limits", query: { page: "2" }, body: undefined });
    await client.admin.orgLimits.listPage({ q: "Blue & Co", page: 2 });
    expect(last()).toEqual({ method: "GET", path: "/v1/admin/orgs/limits", query: { q: "Blue & Co", page: "2" }, body: undefined });
    await client.admin.orgLimits.listPage({ page: 3, perPage: 500 });
    expect(last().query).toEqual({ page: "3", per_page: "500" });
    expectTypeOf<OrgCapView["limits"]>().toMatchTypeOf<{ follows_default?: boolean } | null | undefined>();
  });
});

describe("limits on keys, orgs, members and apps", () => {
  const cases: Array<[string, (c: LiteGenClient) => Promise<unknown>, string, string, unknown]> = [
    ["logs.get", (c) => c.logs.get("litegen-img-1"), "GET", "/v1/logs/litegen-img-1", undefined],
    ["account.connect", (c) => c.account.connect("github"), "POST", "/v1/account/connections/github", undefined],
    ["account.disconnect", (c) => c.account.disconnect("github"), "DELETE", "/v1/account/connections/github", undefined],
    ["account.acceptInvitation", (c) => c.account.acceptInvitation("t/1"), "POST", "/v1/account/invitations/t%2F1/accept", undefined],
    ["admin.orgLimits.get", (c) => c.admin.orgLimits.get("o/1"), "GET", "/v1/admin/orgs/o%2F1/limits", undefined],
    ["admin.orgLimits.set", (c) => c.admin.orgLimits.set("o1", limits), "PUT", "/v1/admin/orgs/o1/limits", limits],
    ["admin.orgLimits.delete", (c) => c.admin.orgLimits.delete("o1"), "DELETE", "/v1/admin/orgs/o1/limits", undefined],
    ["admin.orgLimits.resetSpend", (c) => c.admin.orgLimits.resetSpend("o1"), "POST", "/v1/admin/orgs/o1/limits/reset", undefined],
    ["keys.limits.get", (c) => c.keys.limits.get("k/1"), "GET", "/v1/keys/k%2F1/limits", undefined],
    ["keys.limits.set", (c) => c.keys.limits.set("k1", limits), "PUT", "/v1/keys/k1/limits", limits],
    ["keys.limits.delete", (c) => c.keys.limits.delete("k1"), "DELETE", "/v1/keys/k1/limits", undefined],
    ["keys.limits.resetSpend", (c) => c.keys.limits.resetSpend("k1"), "POST", "/v1/keys/k1/limits/reset", undefined],
    ["keys.get", (c) => c.keys.get("k1"), "GET", "/v1/keys/k1", undefined],
    ["keys.block", (c) => c.keys.block("k1"), "POST", "/v1/keys/k1/block", undefined],
    ["keys.unblock", (c) => c.keys.unblock("k1"), "POST", "/v1/keys/k1/unblock", undefined],
    ["orgs.limits.get", (c) => c.orgs.limits.get("o1"), "GET", "/v1/orgs/o1/limits", undefined],
    ["orgs.limits.set", (c) => c.orgs.limits.set("o1", limits), "PUT", "/v1/orgs/o1/limits", limits],
    ["orgs.limits.delete", (c) => c.orgs.limits.delete("o1"), "DELETE", "/v1/orgs/o1/limits", undefined],
    ["orgs.limits.resetSpend", (c) => c.orgs.limits.resetSpend("o1"), "POST", "/v1/orgs/o1/limits/reset", undefined],
    ["orgs.memberLimits.get", (c) => c.orgs.memberLimits.get("o1", "u1"), "GET", "/v1/orgs/o1/members/u1/limits", undefined],
    ["orgs.memberLimits.set", (c) => c.orgs.memberLimits.set("o1", "u1", limits), "PUT", "/v1/orgs/o1/members/u1/limits", limits],
    ["orgs.memberLimits.delete", (c) => c.orgs.memberLimits.delete("o1", "u1"), "DELETE", "/v1/orgs/o1/members/u1/limits", undefined],
    ["orgs.memberLimits.resetSpend", (c) => c.orgs.memberLimits.resetSpend("o1", "u1"), "POST", "/v1/orgs/o1/members/u1/limits/reset", undefined],
    ["apps.limits.get", (c) => c.apps.limits.get("a1"), "GET", "/v1/apps/a1/limits", undefined],
    ["apps.limits.set", (c) => c.apps.limits.set("a1", limits), "PUT", "/v1/apps/a1/limits", limits],
    ["apps.limits.delete", (c) => c.apps.limits.delete("a1"), "DELETE", "/v1/apps/a1/limits", undefined],
    ["apps.limits.resetSpend", (c) => c.apps.limits.resetSpend("a1"), "POST", "/v1/apps/a1/limits/reset", undefined],
    ["apps.access.get", (c) => c.apps.access.get("a/1"), "GET", "/v1/apps/a%2F1/access", undefined],
    ["apps.access.put", (c) => c.apps.access.put("a1", { mode: "signed", signed_url_ttl_seconds: 900 }), "PUT", "/v1/apps/a1/access", { mode: "signed", signed_url_ttl_seconds: 900 }],
  ];
  for (const [name, call, method, path, body] of cases) {
    it(`${name} → ${method} ${path}`, async () => {
      const { client, last } = recordingClient();
      await call(client);
      expect(last()).toEqual({ method, path, query: {}, body });
    });
  }

  it("limits.list unwraps data and sends filters", async () => {
    const { client, last } = recordingClient({ data: [{ entity_type: "org" }] });
    expect(await client.limits.list()).toEqual([{ entity_type: "org" }]);
    expect(last()).toMatchObject({ method: "GET", path: "/v1/limits", query: {} });
    await client.limits.list({ entityType: "app", orgId: "o2" });
    expect(last().query).toEqual({ entity_type: "app", org_id: "o2" });
  });

  it("limits.me unwraps data", async () => {
    const { client, last } = recordingClient({ data: [{ entity_type: "key" }] });
    expect(await client.limits.me()).toEqual([{ entity_type: "key" }]);
    expect(last().path).toBe("/v1/limits/me");
  });

  // A key with nothing but a quota of its own has no row: `me` alone read as if nothing limited it.
  it("limits.mine brings what no row has: the key's own quota and rate, and who restricts its models", async () => {
    const all = { data: [], total: 0, page: 1, per_page: 500, total_pages: 0, key: { token_quota: 0.5, tokens_used: 0.1, rpm_limit: 30 }, models_restricted_by: ["org"] };
    const { client, last } = recordingClient(all);
    expect(await client.limits.mine()).toEqual(all);
    expect(last()).toEqual({ method: "GET", path: "/v1/limits/me", query: {}, body: undefined });
  });
});

describe("endUsers", () => {
  it("covers CRUD, block and limits, with an optional org", async () => {
    const { client, last } = recordingClient({ data: [{ id: "c1" }] });
    expect(await client.endUsers.list()).toEqual([{ id: "c1" }]);
    expect(last()).toEqual({ method: "GET", path: "/v1/end-users", query: {}, body: undefined });

    await client.endUsers.create({ id: "c1", alias: "Jane" }, { orgId: "o9" });
    expect(last()).toEqual({ method: "POST", path: "/v1/end-users", query: { org_id: "o9" }, body: { id: "c1", alias: "Jane" } });

    const ops: Array<[() => Promise<unknown>, string, string]> = [
      [() => client.endUsers.get("c 1"), "GET", "/v1/end-users/c%201"],
      [() => client.endUsers.update("c1", { blocked: true }), "PATCH", "/v1/end-users/c1"],
      [() => client.endUsers.delete("c1"), "DELETE", "/v1/end-users/c1"],
      [() => client.endUsers.block("c1"), "POST", "/v1/end-users/c1/block"],
      [() => client.endUsers.unblock("c1"), "POST", "/v1/end-users/c1/unblock"],
      [() => client.endUsers.limits.get("c1"), "GET", "/v1/end-users/c1/limits"],
      [() => client.endUsers.limits.set("c1", limits), "PUT", "/v1/end-users/c1/limits"],
      [() => client.endUsers.limits.delete("c1"), "DELETE", "/v1/end-users/c1/limits"],
      [() => client.endUsers.limits.resetSpend("c1", { orgId: "o2" }), "POST", "/v1/end-users/c1/limits/reset"],
    ];
    for (const [call, method, path] of ops) {
      await call();
      expect(last()).toMatchObject({ method, path });
    }
    expect(last().query).toEqual({ org_id: "o2" });
  });
});

describe("spend", () => {
  it("report maps camelCase options to query params", async () => {
    const { client, last } = recordingClient({ data: [] });
    await client.spend.report();
    expect(last()).toMatchObject({ method: "GET", path: "/v1/spend/report", query: {} });
    await client.spend.report({
      groupBy: "end_user",
      from: "2026-10-01",
      to: "2026-10-31",
      orgId: "o1",
      appId: "a1",
      keyId: "k1",
      userId: "u1",
      endUser: "c1",
      model: "openai/gpt-image-2",
      provider: "openai",
      tag: "beta",
    });
    expect(last().query).toEqual({
      group_by: "end_user",
      from: "2026-10-01",
      to: "2026-10-31",
      org_id: "o1",
      app_id: "a1",
      key_id: "k1",
      user_id: "u1",
      end_user: "c1",
      model: "openai/gpt-image-2",
      provider: "openai",
      tag: "beta",
    });
  });

  it("logs pages", async () => {
    const { client, last } = recordingClient({ data: [], total: 0 });
    await client.spend.logs({ page: 2, perPage: 25, tag: "x" });
    expect(last()).toMatchObject({ path: "/v1/spend/logs", query: { page: "2", per_page: "25", tag: "x" } });
  });
});

describe("admin", () => {
  it("models: list/get/create/replace/setDisabled/delete", async () => {
    const { client, last } = recordingClient({ data: [{ id: "m" }] });
    expect(await client.admin.models.list()).toEqual([{ id: "m" }]);
    expect(last().path).toBe("/v1/admin/models");
    const schema = { id: "mock/x", provider: "mock" } as never;
    await client.admin.models.create(schema);
    expect(last()).toMatchObject({ method: "POST", path: "/v1/admin/models", body: schema });
    await client.admin.models.get("mock/x");
    expect(last()).toMatchObject({ method: "GET", path: "/v1/admin/models/mock%2Fx" });
    await client.admin.models.replace("mock/x", schema);
    expect(last()).toMatchObject({ method: "PUT", path: "/v1/admin/models/mock%2Fx", body: schema });
    await client.admin.models.setDisabled("mock/x", true);
    expect(last()).toMatchObject({ method: "PATCH", body: { disabled: true } });
    await client.admin.models.delete("mock/x");
    expect(last()).toMatchObject({ method: "DELETE", path: "/v1/admin/models/mock%2Fx" });
  });

  it("providers: list/get/configure/reset", async () => {
    const { client, last } = recordingClient({ data: [{ name: "openai" }] });
    expect(await client.admin.providers.list()).toEqual([{ name: "openai" }]);
    await client.admin.providers.get("openai");
    expect(last()).toMatchObject({ method: "GET", path: "/v1/admin/providers/openai" });
    await client.admin.providers.configure("openai", { api_key: "sk", api_base: "https://x" });
    expect(last()).toMatchObject({ method: "PUT", path: "/v1/admin/providers/openai", body: { api_key: "sk", api_base: "https://x" } });
    await client.admin.providers.reset("openai");
    expect(last()).toMatchObject({ method: "DELETE", path: "/v1/admin/providers/openai" });
  });

  it("providers: importKeys sends what to import, never a key", async () => {
    const answer: ImportProviderKeysResponse = {
      file: "/keys/litegen.env", dry_run: true, unmatched: [], other_variables: 0, unreadable_lines: 0, warnings: [],
      data: [{ provider: "fal", status: "imported", variables: ["FAL_KEY"], key_hint: "…9c1e", detail: null }],
    };
    const { client, last } = recordingClient(answer);
    const body: ImportProviderKeysRequest = { file: "/keys/litegen.env", dry_run: true, variables: { MY_FAL: "fal" } };
    expect(await client.admin.providers.importKeys(body)).toEqual(answer);
    expect(last()).toEqual({ method: "POST", path: "/v1/admin/providers/import-keys", query: {}, body });
    await client.admin.providers.importKeys();
    expect(last()).toMatchObject({ method: "POST", body: {} });
    expectTypeOf(client.admin.providers.importKeys).returns.resolves.toEqualTypeOf<ImportProviderKeysResponse>();
  });

  it("providers: patch changes only what it sends", async () => {
    const { client, last } = recordingClient({ name: "openai" });
    const body: PatchProviderConfigRequest = { api_base: null, enabled: false, extra_headers: { "X-Gateway": "t" } };
    expect(await client.admin.providers.patch("open/ai", body)).toEqual({ name: "openai" });
    expect(last()).toEqual({ method: "PATCH", path: "/v1/admin/providers/open%2Fai", query: {}, body });
    expectTypeOf(client.admin.providers.patch).returns.resolves.toEqualTypeOf<ProviderConfigView>();
  });

  it("routes and settings", async () => {
    const { client, last } = recordingClient({});
    await client.admin.routes.get();
    expect(last()).toMatchObject({ method: "GET", path: "/v1/admin/routes" });
    const routes = [{ model: "openai/*", deployments: [{ provider: "openai" }] }] as never;
    await client.admin.routes.replace(routes);
    expect(last()).toMatchObject({ method: "PUT", path: "/v1/admin/routes", body: { routes } });
    await client.admin.routes.reset();
    expect(last()).toMatchObject({ method: "DELETE", path: "/v1/admin/routes" });
    await client.admin.settings.get();
    expect(last()).toMatchObject({ method: "GET", path: "/v1/admin/settings" });
    await client.admin.settings.update({ cost_markup_percent: 10 });
    expect(last()).toMatchObject({ method: "PUT", path: "/v1/admin/settings", body: { cost_markup_percent: 10 } });
  });

  it("settings carry the cache's memory bound, set and in force", async () => {
    expectTypeOf<GatewaySettings["cache_max_bytes"]>().toEqualTypeOf<number | null | undefined>();
    expectTypeOf<GatewaySettingsView["effective_cache"]["max_bytes"]>().toEqualTypeOf<number>();
    const { client, last } = recordingClient({});
    await client.admin.settings.update({ cache_max_bytes: 268_435_456 });
    expect(last()).toMatchObject({ method: "PUT", path: "/v1/admin/settings", body: { cache_max_bytes: 268_435_456 } });
  });
});

describe("invitations", () => {
  it("an invitation made answers its token and link (no email is sent)", async () => {
    const invite: InviteResponse = {
      id: "inv1", email: "a@example.com", role: "member", org_id: "o1", expires_at: "2026-11-22T00:00:00Z",
      token: "tok", invite_url: null,
    };
    const { client, last } = recordingClient(invite);
    expect(await client.orgs.members.invite("o1", { email: "a@example.com", role: "member" })).toEqual(invite);
    expect(last()).toEqual({ method: "POST", path: "/v1/orgs/o1/members", query: {}, body: { email: "a@example.com", role: "member" } });
    expectTypeOf(client.orgs.members.invite).returns.resolves.toEqualTypeOf<InviteResponse>();
    expectTypeOf(client.users.invite).returns.resolves.toEqualTypeOf<InviteResponse>();
  });

  it("orgs.invitations.list → GET the org's pending invitations, a bare array", async () => {
    const pending: PendingInvitation[] = [{
      id: "inv1", email: "a@example.com", role: "member", org_id: "o/1", invited_by: null,
      created_at: "2026-11-15T00:00:00Z", expires_at: "2026-11-22T00:00:00Z",
    }];
    const { client, last } = recordingClient(pending);
    expect(await client.orgs.invitations.list("o/1")).toEqual(pending);
    expect(last()).toEqual({ method: "GET", path: "/v1/orgs/o%2F1/invitations", query: {}, body: undefined });
  });

  it("orgs.invitations.revoke → DELETE one, answered 204", async () => {
    const calls: Array<{ method: string; url: string }> = [];
    const fetchImpl = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      calls.push({ method: init?.method ?? "GET", url: String(input) });
      return new Response(null, { status: 204 });
    }) as unknown as typeof fetch;
    const client = new LiteGenClient({ baseUrl: "http://gw", fetch: fetchImpl });
    await expect(client.orgs.invitations.revoke("o1", "inv/1")).resolves.toBeUndefined();
    expect(calls).toEqual([{ method: "DELETE", url: "http://gw/v1/orgs/o1/invitations/inv%2F1" }]);
  });
});

describe("keys.patch, a merge patch", () => {
  it("sends null to clear, and a field left out stays", async () => {
    expectTypeOf<PatchKeyBody["expires_at"]>().toEqualTypeOf<string | null | undefined>();
    expectTypeOf<PatchKeyBody["is_active"]>().toEqualTypeOf<boolean | undefined>();
    const { client, last } = recordingClient({ id: "k1" });
    const body: PatchKeyBody = { expires_at: null, token_quota: null, rpm_limit: null, webhook_url: null };
    await client.keys.patch("k/1", body);
    expect(last()).toEqual({ method: "PATCH", path: "/v1/keys/k%2F1", query: {}, body });
    await client.keys.patch("k1", { expires_at: "2027-01-01T00:00:00Z", is_active: false });
    expect(last().body).toEqual({ expires_at: "2027-01-01T00:00:00Z", is_active: false });
  });
});

describe("the audit log and webhook deliveries", () => {
  it("an audit entry names the org it is filed under, absent for one filed under none", () => {
    expectTypeOf<AuditLogEntry["org_id"]>().toEqualTypeOf<string | null | undefined>();
  });

  it("audit.list and audit.exportCsv pass org_id (the master key reads any org's entries)", async () => {
    const { client, last } = recordingClient({ data: [], total: 0, page: 1, per_page: 50, total_pages: 0 });
    await client.audit.list({ org_id: "o/1", action: "key.create" });
    expect(last()).toMatchObject({ method: "GET", path: "/v1/audit", query: { page: "1", per_page: "50", action: "key.create", org_id: "o/1" } });
    await client.audit.exportCsv({ org_id: "o2" });
    expect(last()).toMatchObject({ method: "GET", path: "/v1/audit", query: { format: "csv", org_id: "o2" } });
    await client.audit.list({});
    expect(last().query).not.toHaveProperty("org_id");
  });

  it("audit.get reads one entry whole, which a list may have left something out of", async () => {
    expectTypeOf<AuditLogEntry["left_out"]>().toEqualTypeOf<string[] | undefined>();
    const { client, last } = recordingClient({ id: "e/1" });
    await client.audit.get("e/1");
    expect(last()).toMatchObject({ method: "GET", path: "/v1/audit/e%2F1", query: {} });
    // The master key reads another organization's, as with `list`.
    await client.audit.get("e1", { org_id: "o/2" });
    expect(last()).toMatchObject({ method: "GET", path: "/v1/audit/e1", query: { org_id: "o/2" } });
    expectTypeOf<WebhookDelivery["left_out"]>().toEqualTypeOf<string[] | undefined>();
  });

  it("a webhook delivery attempt names the delivery it belongs to", async () => {
    expectTypeOf<WebhookDelivery["delivery_id"]>().toEqualTypeOf<string | null>();
    const row = {
      id: "a1", key_id: "k1", generation_id: "g1", url: "https://hooks.example.com/x", attempt_number: 2,
      status_code: 200, success: true, response_body: "ok", error_message: null, payload_json: "{}",
      created_at: "2026-11-15T00:00:00Z", delivery_id: "whd-0b6e1a64-6a8f-4c6c-9d7e-3a0c0f3f1e2d",
    } satisfies WebhookDelivery;
    const { client } = recordingClient({ data: [row], total: 1, page: 1, per_page: 20, total_pages: 1 });
    expect((await client.keys.listWebhookDeliveries("k1", { page: 1, per_page: 20 })).data[0]?.delivery_id).toBe(row.delivery_id);
  });

  it("an attempt a list leaves something out of is read with its own id", async () => {
    const { client, last } = recordingClient({ id: "wh/1", payload_json: "{}" });
    expect((await client.keys.getWebhookDelivery("k/1", "wh/1")).payload_json).toBe("{}");
    expect(last()).toEqual({ method: "GET", path: "/v1/keys/k%2F1/webhook-deliveries/wh%2F1", query: {}, body: undefined });
  });
});

describe("keys.redeliverWebhookDelivery", () => {
  it("POSTs the delivery's redeliver and answers its state (202)", async () => {
    const state: WebhookDeliveryState = {
      delivery_id: "whd-1", generation_id: "g1", status: "pending", attempts: 0,
      next_attempt_at: "2026-11-15T00:00:00Z", created_at: "2026-11-15T00:00:00Z",
      last_status_code: null, last_error: null, finished_at: null, redelivered_at: "2026-11-15T00:00:00Z",
    };
    const { client, last } = recordingClient(state);
    expect(await client.keys.redeliverWebhookDelivery("k/1", "whd-1")).toEqual(state);
    expect(last()).toEqual({ method: "POST", path: "/v1/keys/k%2F1/webhook-deliveries/whd-1/redeliver", query: {}, body: undefined });
    expectTypeOf(client.keys.redeliverWebhookDelivery).returns.resolves.toEqualTypeOf<WebhookDeliveryState>();
  });
});

describe("lists the server answers in pages", () => {
  /** A gateway holding `pages`; it records the query of each request. */
  function paged(pages: unknown[][]) {
    const queries: Array<Record<string, string>> = [];
    const fetchImpl = vi.fn(async (input: RequestInfo | URL) => {
      const query = Object.fromEntries(new URL(String(input)).searchParams);
      queries.push(query);
      const page = Number(query.page ?? 1);
      const answer = { data: pages[page - 1] ?? [], total: pages.flat().length, page, per_page: 2, total_pages: pages.length };
      return new Response(JSON.stringify(answer), { status: 200, headers: { "Content-Type": "application/json" } });
    }) as unknown as typeof fetch;
    return { client: new LiteGenClient({ baseUrl: "http://gw", fetch: fetchImpl }), queries };
  }

  it("list reads them all, and a row that moved down a page meanwhile comes once", async () => {
    const users = paged([[{ id: "c" }, { id: "b" }], [{ id: "b" }, { id: "a" }], [{ id: "z" }]]);
    expect(await users.client.endUsers.list({ orgId: "o1" })).toEqual([{ id: "c" }, { id: "b" }, { id: "a" }, { id: "z" }]);
    expect(users.queries).toEqual([{ org_id: "o1" }, { org_id: "o1", page: "2" }, { org_id: "o1", page: "3" }]);

    const row = (entity_type: string, entity_id: string) => ({ entity_type, entity_id });
    const limits = paged([[row("key", "1"), row("app", "1")], [row("app", "1"), row("key", "2")]]);
    expect(await limits.client.limits.list({ entityType: "key" })).toEqual([row("key", "1"), row("app", "1"), row("key", "2")]);
    expect(limits.queries).toEqual([{ entity_type: "key" }, { entity_type: "key", page: "2" }]);
  });

  it("listPage reads one, with the totals beside it", async () => {
    const { client, queries } = paged([[{ id: "c" }, { id: "b" }], [{ id: "a" }]]);
    expect(await client.endUsers.listPage({ page: 2, perPage: 2 })).toEqual({ data: [{ id: "a" }], total: 3, page: 2, per_page: 2, total_pages: 2 });
    await client.limits.listPage({ entityType: "app", perPage: 10 });
    expect(queries).toEqual([{ page: "2", per_page: "2" }, { entity_type: "app", per_page: "10" }]);
  });
});

describe("lists that have no page size", () => {
  const lists: Array<[string, (c: LiteGenClient) => Promise<unknown>, string]> = [
    ["/v1/keys", c => c.keys.list(), "id"],
    ["/v1/users", c => c.users.list(), "id"],
    ["/v1/account/sessions", c => c.account.listSessions(), "id"],
    ["/v1/oauth/grants", c => c.oauth.listGrants(), "id"],
    ["/v1/orgs", c => c.orgs.list(), "id"],
    ["/v1/orgs/o1/apps", c => c.orgs.apps.list("o1"), "id"],
    ["/v1/orgs/o1/members", c => c.orgs.members.list("o1"), "user_id"],
    ["/v1/orgs/o1/invitations", c => c.orgs.invitations.list("o1"), "id"],
  ];
  /** A gateway with `pages` of such a list; it says how many rows there are when they aren't all in the answer. */
  function gateway(pages: unknown[][], total?: number) {
    const asked: string[] = [];
    const fetchImpl = vi.fn(async (input: RequestInfo | URL) => {
      const url = new URL(String(input));
      asked.push(url.pathname + url.search);
      const rows = pages[Number(url.searchParams.get("page") ?? 1) - 1] ?? [];
      const headers: Record<string, string> = { "Content-Type": "application/json", ...(total && { "X-Litegen-Truncated": `${rows.length} of ${total}` }) };
      return new Response(JSON.stringify(url.pathname === "/v1/keys" ? { data: rows } : rows), { status: 200, headers });
    }) as unknown as typeof fetch;
    return { client: new LiteGenClient({ baseUrl: "http://gw", fetch: fetchImpl }), asked };
  }

  it.each(lists)("%s is read to its end", async (path, ask, id) => {
    const row = (n: string) => ({ [id]: n });
    const long = gateway([[row("c"), row("b")], [row("b"), row("a")]], 10_003);
    expect(await ask(long.client)).toEqual([row("c"), row("b"), row("a")]);
    expect(long.asked).toEqual([path, `${path}?page=2`]);
    const short = gateway([[row("c")]]);
    expect(await ask(short.client)).toEqual([row("c")]);
    expect(short.asked).toEqual([path]);
  });
});

describe("what the last days came to", () => {
  it("stats.get counts back `days`, and a spend report groups by the hour", async () => {
    const { client, last } = recordingClient({ data: [] });
    await client.stats.get({ days: 7, metadata: { project: "castle" } });
    expect(last()).toMatchObject({ path: "/v1/stats", query: { days: "7", "metadata.project": "castle" } });
    await client.spend.report({ groupBy: "hour" as never });
    expect(last()).toMatchObject({ path: "/v1/spend/report", query: { group_by: "hour" } });
  });
});

describe("RoutingStrategy", () => {
  it("has the values a route's `strategy` takes, as the document lists them", async () => {
    const spec = JSON.parse(await readFile(new URL("../../openapi.json", import.meta.url), "utf8"));
    const listed = spec.components.schemas.RouteSpec.properties.strategy.description.match(/(?<=`)\w+(?=`)/g);
    expect(Object.values(RoutingStrategy).sort()).toEqual(listed.sort());
  });
});

describe("an organization's models", () => {
  it("allowedModels.set takes a mode, or models alone as before", async () => {
    const { client, last } = recordingClient({ mode: "select", models: ["fal/flux-dev"] });
    expectTypeOf(client.orgs.allowedModels.get).returns.resolves.toEqualTypeOf<{ mode: "all" | "select"; models: string[] }>();
    await client.orgs.allowedModels.set("o1", { mode: "all" });
    expect(last()).toMatchObject({ method: "PUT", path: "/v1/orgs/o1/allowed-models", body: { mode: "all" } });
    await client.orgs.allowedModels.set("o1", { models: ["fal/flux-dev"] });
    expect(last().body).toEqual({ models: ["fal/flux-dev"] });
  });
});

describe("users.passwordResetLink", () => {
  it("POSTs the user's password-reset and answers the link, shown only here", async () => {
    const link: PasswordResetLink = {
      user_id: "u/1", email: "a@example.com", token: "tok", reset_url: null, expires_at: "2026-11-15T13:00:00Z",
    };
    const { client, last } = recordingClient(link);
    expect(await client.users.passwordResetLink("u/1")).toEqual(link);
    expect(last()).toEqual({ method: "POST", path: "/v1/users/u%2F1/password-reset", query: {}, body: undefined });
    expectTypeOf(client.users.passwordResetLink).returns.resolves.toEqualTypeOf<PasswordResetLink>();
  });
});
