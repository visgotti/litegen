import { describe, expect, expectTypeOf, it } from "vitest";
import { LiteGenClient, type AuditLogEntry, type Generation, type PaginatedResponse, type RequestLog, type SpendLogEntry, type WebhookDelivery } from "../src";
import { json, refusal, scripted, type Sent } from "./scripted";

/** A list of `total` rows in pages, which grows by `growth` rows before every page after the first. */
function listOf(total: number, growth = 0) {
  const { fetch, sent } = scripted(({ path }: Sent) => {
    const query = new URL(path, "http://gw").searchParams;
    const [page, per_page] = [Number(query.get("page") ?? 1), Number(query.get("per_page") ?? 50)];
    const there = total + growth * (sent.length - 1);
    // The newest first: what is new is before what was there.
    const rows = Array.from({ length: there }, (_, i) => ({ id: `r${there - i}` }));
    return json({ data: rows.slice((page - 1) * per_page, page * per_page), total: there, page, per_page, total_pages: Math.ceil(there / per_page) });
  });
  return { client: new LiteGenClient({ baseUrl: "http://gw", fetch }), sent };
}

const LISTS: Array<[string, string, (c: LiteGenClient, per_page: number, page?: number) => Promise<{ data: Array<{ id: string }> }> & AsyncIterable<{ id: string }>]> = [
  ["generations.list", "/v1/generations", (c, per_page, page) => c.generations.list({ per_page, page })],
  ["logs.list", "/v1/logs", (c, per_page, page) => c.logs.list({ per_page, page })],
  ["audit.list", "/v1/audit", (c, per_page, page) => c.audit.list({ per_page, page })],
  ["keys.listWebhookDeliveries", "/v1/keys/k1/webhook-deliveries", (c, per_page, page) => c.keys.listWebhookDeliveries("k1", { per_page, page })],
  ["spend.logs", "/v1/spend/logs", (c, perPage, page) => c.spend.logs({ perPage, page })],
];

describe.each(LISTS)("%s", (_name, route, list) => {
  const idsOf = async (rows: AsyncIterable<{ id: string }>) => {
    const ids: string[] = [];
    for await (const row of rows) ids.push(row.id);
    return ids;
  };

  it("awaited is its page, and gone through with `for await` is every row", async () => {
    const { client, sent } = listOf(7);
    expect((await list(client, 3)).data.map((row) => row.id)).toEqual(["r7", "r6", "r5"]);
    expect(sent).toHaveLength(1);
    expect(await idsOf(list(client, 3))).toEqual(["r7", "r6", "r5", "r4", "r3", "r2", "r1"]);
    expect(sent.slice(1).map((r) => new URL(r.path, "http://gw").searchParams.get("page") ?? "1")).toEqual(["1", "2", "3"]);
    for (const { path } of sent) expect(path.split("?")[0]).toBe(route);
  });

  it("starts at the page it is given, and brings no row twice while new ones come in", async () => {
    expect(await idsOf(list(listOf(7).client, 3, 2))).toEqual(["r4", "r3", "r2", "r1"]);
    expect(await idsOf(list(listOf(7, 1).client, 3))).toEqual(["r7", "r6", "r5", "r4", "r3", "r2", "r1"]);
    expect(await idsOf(list(listOf(0).client, 3))).toEqual([]);
  });

  it("asks for no more pages than are gone through", async () => {
    const { client, sent } = listOf(90);
    for await (const row of list(client, 3)) if (row.id === "r86") break;
    expect(sent).toHaveLength(2);
  });
});

describe("a list gone through", () => {
  it("keeps its filters from page to page", async () => {
    const { client, sent } = listOf(4);
    for await (const row of client.logs.list({ per_page: 2, status: "failed", metadata: { project: "a" } })) void row;
    expect(sent.map((r) => r.path)).toEqual([1, 2].map((page) => `/v1/logs?page=${page}&per_page=2&status=failed&metadata.project=a`));
  });

  it("throws the refusal of any of its pages", async () => {
    const page = json({ data: [{ id: "a" }], total: 2, page: 1, per_page: 1, total_pages: 2 });
    const client = new LiteGenClient({ fetch: scripted(page, refusal(403, "forbidden")).fetch });
    const ids: string[] = [];
    await expect((async () => {
      for await (const row of client.generations.list()) ids.push(row.id);
    })()).rejects.toMatchObject({ code: "forbidden" });
    expect(ids).toEqual(["a"]);
  });

  it("is typed as its rows", () => {
    type Row<L> = L extends AsyncIterable<infer T> ? T : never;
    expectTypeOf<Row<ReturnType<LiteGenClient["generations"]["list"]>>>().toEqualTypeOf<Generation>();
    expectTypeOf<Row<ReturnType<LiteGenClient["logs"]["list"]>>>().toEqualTypeOf<RequestLog>();
    expectTypeOf<Row<ReturnType<LiteGenClient["audit"]["list"]>>>().toEqualTypeOf<AuditLogEntry>();
    expectTypeOf<Row<ReturnType<LiteGenClient["keys"]["listWebhookDeliveries"]>>>().toEqualTypeOf<WebhookDelivery>();
    expectTypeOf<Row<ReturnType<LiteGenClient["spend"]["logs"]>>>().toEqualTypeOf<SpendLogEntry>();
    expectTypeOf<Awaited<ReturnType<LiteGenClient["generations"]["list"]>>>().toEqualTypeOf<PaginatedResponse<Generation>>();
  });
});
