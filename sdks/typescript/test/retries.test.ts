import { afterEach, describe, expect, it, vi } from "vitest";
import { LiteGenAPIError, LiteGenClient, LiteGenTimeoutError, type LiteGenClientOptions, type RequestOptions } from "../src";
import { json, noAnswer, refusal, scripted, type Scripted } from "./scripted";

const NOW = { "retry-after": "0" };
const IMAGE = { id: "litegen-img-1", created: 1, model: "m", provider: "p", data: [] };
const JOB = { id: "litegen-job-1", status: "completed", progress: 100, created: 1, model: "m", provider: "p" };
const REQUEST = { model: "m", prompt: "x" };

function clientOf(answers: Scripted[], opts: LiteGenClientOptions = {}) {
  const { fetch, sent } = scripted(...answers);
  return { client: new LiteGenClient({ fetch, ...opts }), sent };
}

/** What a call that must fail throws. */
const thrownBy = (call: PromiseLike<unknown>) => Promise.resolve(call).then(() => expect.fail("it should have thrown"), (e: unknown) => e);

/** What a call comes to when its pauses, two minutes of them at most, take no time. */
async function atOnce<T>(call: () => PromiseLike<T>): Promise<T> {
  vi.useFakeTimers();
  const ended = Promise.resolve(call());
  ended.catch(() => {}); // it may fail before anybody hears of it
  await vi.advanceTimersByTimeAsync(120_000);
  vi.useRealTimers();
  return ended;
}

afterEach(() => void vi.useRealTimers());

describe("a read that fails for the moment", () => {
  it.each([429, 502, 503, 504])("is sent again after a %i, twice at most", async (status) => {
    const failing = refusal(status, "for_now", NOW);
    const through = clientOf([failing, failing, json({ id: "k1" })]);
    expect(await through.client.keys.get("k1")).toEqual({ id: "k1" });
    expect(through.sent).toHaveLength(3);

    const not = clientOf([failing]);
    expect(await thrownBy(not.client.keys.get("k1"))).toMatchObject({ status, code: "for_now" });
    expect(not.sent).toHaveLength(3);
  });

  it("is sent again when no answer came, or only the beginning of one", async () => {
    const brokenOff = () => new Response(new ReadableStream({ pull: (body) => body.error(new TypeError("terminated")) }));
    const { client, sent } = clientOf([noAnswer(), brokenOff, json({ id: "k1" })]);
    expect(await atOnce(() => client.keys.get("k1"))).toEqual({ id: "k1" });
    expect(sent).toHaveLength(3);
  });

  it.each([400, 401, 403, 404, 409, 422, 500])("is not sent again after a %i", async (status) => {
    const { client, sent } = clientOf([refusal(status, "no", NOW)]);
    expect(await thrownBy(client.keys.get("k1"))).toMatchObject({ status });
    expect(sent).toHaveLength(1);
  });

  it("follows what the server says of it over what its status does", async () => {
    const again = clientOf([refusal(500, "odd", { ...NOW, "x-should-retry": "true" }), json({})]);
    await again.client.keys.get("k1");
    expect(again.sent).toHaveLength(2);
    const final = clientOf([refusal(503, "odd", { ...NOW, "x-should-retry": "false" })]);
    await thrownBy(final.client.keys.get("k1"));
    expect(final.sent).toHaveLength(1);
    const said = clientOf([refusal(503, "odd", NOW, { retryable: false })]);
    await thrownBy(said.client.keys.get("k1"));
    expect(said.sent).toHaveLength(1);
  });

  it("waits as long as the server asks, else about half a second, then about one", async () => {
    vi.useFakeTimers();
    const asked = clientOf([refusal(429, "slow_down", { "retry-after": "7" }), json({ id: "k1" })]);
    const answer = asked.client.keys.get("k1");
    await vi.advanceTimersByTimeAsync(6_900);
    expect(asked.sent).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(200);
    expect(await answer).toEqual({ id: "k1" });

    const own = clientOf([refusal(503, "busy"), refusal(503, "busy"), json({ id: "k1" })]);
    const second = own.client.keys.get("k1");
    const sentBy = async (ms: number) => (await vi.advanceTimersByTimeAsync(ms), own.sent.length);
    expect([await sentBy(300), await sentBy(250), await sentBy(500), await sentBy(500)]).toEqual([1, 2, 2, 3]);
    await second;
  });

  it("leaves a wait of more than a minute to its caller", async () => {
    const { client, sent } = clientOf([refusal(429, "locked_out", { "retry-after": "840" })]);
    expect(await thrownBy(client.keys.get("k1"))).toMatchObject({ retryAfterMs: 840_000 });
    expect(sent).toHaveLength(1);
  });

  it("is not sent again when it took longer than it may", async () => {
    const hangs: Scripted = (_sent, init) => new Promise((_, reject) => init.signal!.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError"))));
    const { client, sent } = clientOf([hangs], { timeoutMs: 50 });
    expect(await thrownBy(client.keys.get("k1"))).toBeInstanceOf(LiteGenTimeoutError);
    expect(sent).toHaveLength(1);
  });

  it.each([[0, 1], [1, 2], [4, 5], [-1, 1], [Number.NaN, 1]])("is sent again as often as the client's `maxRetries` says: %d", async (maxRetries, times) => {
    const { client, sent } = clientOf([refusal(503, "busy", NOW)], { maxRetries });
    await thrownBy(client.keys.get("k1"));
    expect(sent).toHaveLength(times);
  });

  it("stops waiting when its caller does", async () => {
    const { client, sent } = clientOf([refusal(503, "busy", { "retry-after": "30" })]);
    const abort = new AbortController();
    setTimeout(() => abort.abort(), 20);
    expect(await thrownBy(client.keys.get("k1", abort.signal))).toMatchObject({ name: "AbortError" });
    expect(sent).toHaveLength(1);
  });

  it("tells `onError` only of the refusal it throws, and `onResponse` of every answer", async () => {
    const errors: number[] = [];
    const answers: number[] = [];
    const opts = { onError: (status: number) => void errors.push(status), onResponse: (r: { status: number }) => void answers.push(r.status) };
    await clientOf([refusal(503, "busy", NOW), json({})], opts).client.keys.get("k1");
    expect([errors, answers]).toEqual([[], [503, 200]]);
    await thrownBy(clientOf([refusal(503, "busy", NOW)], opts).client.keys.get("k1"));
    expect([errors, answers]).toEqual([[503], [503, 200, 503, 503, 503]]);
  });

  it("is a price too, which costs nothing to ask", async () => {
    for (const quote of [(c: LiteGenClient) => c.images.estimateCost(REQUEST), (c: LiteGenClient) => c.videos.estimateCost(REQUEST), (c: LiteGenClient) => c.models3d.estimateCost(REQUEST)]) {
      const { client, sent } = clientOf([refusal(503, "busy", NOW), json({ total_cost_usd: 1 })]);
      expect(await quote(client)).toEqual({ total_cost_usd: 1 });
      expect(sent).toHaveLength(2);
    }
  });

  it("isn't a question of how the server is, which is answered as it is now", async () => {
    const report = { status: "degraded", providers: [], cache: { enabled: true } };
    const check = clientOf([json(report, 503, NOW)]);
    expect(await check.client.health.check()).toEqual(report);
    for (const probe of [(c: LiteGenClient) => c.health.ready(), (c: LiteGenClient) => c.health.live()]) {
      const { client, sent } = clientOf([json({ status: "not_ready" }, 503, NOW)]);
      expect(await thrownBy(probe(client))).toMatchObject({ status: 503 });
      expect(sent).toHaveLength(1);
    }
    expect(check.sent).toHaveLength(1);
  });
});

it("a change is sent once, whatever `maxRetries` says", async () => {
  for (const change of [
    (c: LiteGenClient) => c.keys.create("ci"),
    (c: LiteGenClient) => c.keys.revoke("k1"),
    (c: LiteGenClient) => c.keys.limits.set("k1", { max_budget_usd: 5 }),
    (c: LiteGenClient) => c.generations.cancel("g1"),
  ]) {
    const { client, sent } = clientOf([refusal(503, "busy", NOW)], { maxRetries: 5 });
    await thrownBy(change(client));
    expect(sent).toHaveLength(1);
  }
});

/** Every request that is billed. */
const SUBMITS: Array<[string, unknown, (c: LiteGenClient, o?: Omit<RequestOptions, "timeoutMs"> & { idempotencyKey?: string }) => PromiseLike<unknown>]> = [
  ["images.generate", IMAGE, (c, o) => c.images.generate(REQUEST, o)],
  ["images.submit", IMAGE, (c, o) => c.images.submit(REQUEST, o)],
  ["images.segment", { ...IMAGE, masks: [] }, (c, o) => c.images.segment({ model: "m", image: "x", prompts: [] }, o)],
  ["videos.generate", JOB, (c, o) => c.videos.generate(REQUEST, o).submitted],
  ["models3d.generate", JOB, (c, o) => c.models3d.generate(REQUEST, o).submitted],
];

describe.each(SUBMITS)("%s, which is billed", (_name, answer, submit) => {
  const keys = (sent: Array<{ headers: Headers }>) => sent.map((r) => r.headers.get("idempotency-key"));

  it("is sent once unless its caller asks for more", async () => {
    for (const failure of [refusal(503, "server_at_capacity", NOW), noAnswer()]) {
      const { client, sent } = clientOf([failure]);
      await thrownBy(submit(client));
      expect(keys(sent)).toEqual([null]);
    }
  });

  it("is sent again when asked, under one key that the SDK makes, so that it is made once", async () => {
    const failures = [refusal(429, "rate_limit_exceeded", NOW), noAnswer(), refusal(502, "vendor_error", NOW, { retryable: true })];
    const asked = clientOf([...failures, json(answer)]);
    expect(await atOnce(() => submit(asked.client, { maxRetries: 3 }))).toEqual(answer);
    expect(asked.sent).toHaveLength(4);
    expect(keys(asked.sent)[0]).toMatch(/^[!-~]{16,255}$/);
    expect(new Set(keys(asked.sent)).size).toBe(1);

    const everywhere = clientOf([...failures, json(answer)], { maxRetries: 3 });
    expect(await atOnce(() => submit(everywhere.client))).toEqual(answer);
    expect(keys(everywhere.sent)[0]).not.toBe(keys(asked.sent)[0]);

    const not = clientOf([failures[0]!], { maxRetries: 3 });
    await thrownBy(submit(not.client, { maxRetries: 0 }));
    expect(keys(not.sent)).toEqual([null]);
  });

  it("keeps the key its caller gave", async () => {
    const { client, sent } = clientOf([refusal(503, "server_at_capacity", NOW), json(answer)]);
    await submit(client, { maxRetries: 1, idempotencyKey: "order-77" });
    expect(keys(sent)).toEqual(["order-77", "order-77"]);
  });

  it("waits for the one still running, however often it has to ask", async () => {
    const running = refusal(409, "idempotency_request_in_progress", NOW);
    const { client, sent } = clientOf([noAnswer(), running, running, running, running, json(answer, 200, { "idempotent-replayed": "true" })]);
    expect(await atOnce(() => submit(client, { maxRetries: 1 }))).toEqual(answer);
    expect(sent).toHaveLength(6);
    expect(new Set(keys(sent)).size).toBe(1);
  });

  it.each([
    ["the vendor may still be making it", refusal(504, "vendor_timeout", NOW, { retryable: false })],
    ["the server says so", refusal(503, "odd", { ...NOW, "x-should-retry": "false" })],
    ["it was refused as it stands", refusal(400, "prompt_required", NOW)],
    ["there is no money for it", refusal(402, "budget_exceeded", NOW)],
    ["the key was another request's", refusal(409, "idempotency_key_reused", NOW)],
    ["its failure is on record under the key", refusal(502, "vendor_error", { ...NOW, "idempotent-replayed": "true" }, { retryable: true })],
  ])("is not sent again when %s", async (_why, failure) => {
    const { client, sent } = clientOf([failure], { maxRetries: 5 });
    expect(await thrownBy(submit(client))).toBeInstanceOf(LiteGenAPIError);
    expect(sent).toHaveLength(1);
  });
});

describe("a billed request that takes longer than it may", () => {
  it("is asked for again under its key, and answered once it is made", async () => {
    let made = false;
    const answers: Scripted = async (_sent, init) => {
      if (made) return json(IMAGE, 200, { "idempotent-replayed": "true" });
      setTimeout(() => (made = true), 60);
      return new Promise((_, reject) => init.signal!.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError"))));
    };
    const { client, sent } = clientOf([answers], { timeoutMs: 80 });
    expect(await client.images.generate(REQUEST, { maxRetries: 2 })).toEqual(IMAGE);
    expect(sent).toHaveLength(2);
  });

  it("isn't waited for without end: each try has its `timeoutMs`", async () => {
    const { client } = clientOf([refusal(409, "idempotency_request_in_progress", NOW)]);
    const started = Date.now();
    expect(await thrownBy(client.images.generate(REQUEST, { maxRetries: 1, timeoutMs: 100 }))).toMatchObject({ code: "idempotency_request_in_progress" });
    expect(Date.now() - started).toBeGreaterThanOrEqual(150);
    expect(Date.now() - started).toBeLessThan(3_000);
  });
});
