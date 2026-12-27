import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { afterEach, describe, expect, it } from "vitest";
import { LiteGenClient, LiteGenTimeoutError, type AttributionOptions, type RequestOptions } from "../src";
import { json, scripted } from "./scripted";

const IMAGE = { id: "litegen-img-1", created: 1, model: "m", provider: "p", data: [] };
const JOB = { id: "litegen-job-1", status: "completed", progress: 100, created: 1, model: "m", provider: "p" };
const REQUEST = { model: "m", prompt: "x" };

/** Every call that makes something or prices it. A job's own `timeoutMs` is how long to wait for it. */
const CALLS: Array<[string, unknown, (c: LiteGenClient, o: Omit<RequestOptions, "timeoutMs"> & AttributionOptions) => PromiseLike<unknown>]> = [
  ["images.generate", IMAGE, (c, o) => c.images.generate(REQUEST, o)],
  ["images.submit", IMAGE, (c, o) => c.images.submit(REQUEST, o)],
  ["images.segment", { ...IMAGE, masks: [] }, (c, o) => c.images.segment({ model: "m", image: "x", prompts: [] }, o)],
  ["videos.generate", JOB, (c, o) => c.videos.generate(REQUEST, { ...o, intervalMs: 1 })],
  ["models3d.generate", JOB, (c, o) => c.models3d.generate(REQUEST, { ...o, intervalMs: 1 })],
  ["images.estimateCost", {}, (c, o) => c.images.estimateCost(REQUEST, o)],
  ["videos.estimateCost", {}, (c, o) => c.videos.estimateCost(REQUEST, o)],
  ["models3d.estimateCost", {}, (c, o) => c.models3d.estimateCost(REQUEST, o)],
];

/** A header's bytes as the server reads them: UTF-8, one character of the header a byte. */
const utf8 = (value: string | null) => value && new TextDecoder().decode(Uint8Array.from(value, (c) => c.charCodeAt(0)));

const servers: Server[] = [];
afterEach(() => {
  for (const server of servers.splice(0)) {
    server.closeAllConnections();
    server.close();
  }
});

describe.each(CALLS)("%s says whom it is for", (_name, answer, call) => {
  it("in two headers, in any alphabet, and never in the body", async () => {
    const { fetch, sent } = scripted(json(answer));
    await call(new LiteGenClient({ fetch }), { endUser: "李雷 josé", tags: ["summer", "été"] });
    expect(utf8(sent[0]!.headers.get("x-litegen-end-user"))).toBe("李雷 josé");
    expect(utf8(sent[0]!.headers.get("x-litegen-tags"))).toBe("summer,été");
    expect(JSON.stringify(sent[0]!.body)).not.toMatch(/end_?user|tags/i);
  });

  it("and says nothing of it unless asked to", async () => {
    const { fetch, sent } = scripted(json(answer));
    await call(new LiteGenClient({ fetch }), { tags: [] });
    expect([sent[0]!.headers.has("x-litegen-end-user"), sent[0]!.headers.has("x-litegen-tags")]).toEqual([false, false]);
  });

  it("takes headers of its own, over the client's and in any case", async () => {
    const { fetch, sent } = scripted(json(answer));
    const client = new LiteGenClient({ fetch, apiKey: "sk_live_shop", defaultHeaders: { "X-Trace": "client", "X-Kept": "yes" } });
    await call(client, { headers: { "x-trace": "call", authorization: "Bearer sk_live_other" } });
    expect(Object.fromEntries(["x-trace", "x-kept", "authorization"].map((name) => [name, sent[0]!.headers.get(name)]))).toEqual({
      "x-trace": "call",
      "x-kept": "yes",
      authorization: "Bearer sk_live_other",
    });
  });
});

describe("the options of one call", () => {
  it("refuse a tag that holds a comma, which would come to the server as two", async () => {
    const { fetch, sent } = scripted(json(IMAGE));
    await expect(new LiteGenClient({ fetch }).images.generate(REQUEST, { tags: ["red, blue"] })).rejects.toThrow(/comma/);
    expect(sent).toHaveLength(0);
  });

  it("go with a job's status reads as far as they say how to ask, not whom the job is for", async () => {
    const { fetch, sent } = scripted(json({ ...JOB, status: "processing" }), json({ ...JOB, status: "processing" }), json(JOB));
    await new LiteGenClient({ fetch }).videos.generate(REQUEST, {
      endUser: "alice", tags: ["a"], idempotencyKey: "k", keepOutputs: false, headers: { "x-trace": "t" }, intervalMs: 1,
    });
    expect(sent.map((r) => r.method)).toEqual(["POST", "GET", "GET"]);
    for (const read of sent.slice(1)) {
      expect(read.headers.get("x-trace")).toBe("t");
      for (const name of ["x-litegen-end-user", "x-litegen-tags", "idempotency-key", "x-litegen-keep-outputs"]) expect(read.headers.has(name)).toBe(false);
    }
  });

  it("and the client's own headers never come twice, whatever case they are written in", async () => {
    const { fetch, sent } = scripted(json({}));
    const client = new LiteGenClient({ fetch, apiKey: "sk_live_shop", defaultHeaders: { authorization: "Bearer old", "content-type": "application/x-json" } });
    await client.models.list();
    expect(sent[0]!.headers.get("authorization")).toBe("Bearer sk_live_shop");
    expect(sent[0]!.headers.get("content-type")).toBe("application/x-json");
  });

  it("leave a price to be asked for again as often as a read, unless they say how often", async () => {
    const busy = json({ error: { message: "busy", type: "api_error", code: "busy" } }, 503, { "retry-after": "0" });
    for (const [maxRetries, times] of [[undefined, 3], [0, 1], [4, 5]] as const) {
      const { fetch, sent } = scripted(busy);
      await expect(new LiteGenClient({ fetch }).images.estimateCost(REQUEST, { maxRetries })).rejects.toMatchObject({ status: 503 });
      expect(sent).toHaveLength(times);
    }
  });

  it("are a signal alone where that was all a call took", async () => {
    const { fetch, sent } = scripted(json({}));
    const client = new LiteGenClient({ fetch });
    const { signal } = new AbortController();
    await client.images.generate(REQUEST, signal);
    await client.images.estimateCost(REQUEST, signal);
    await client.videos.estimateCost(REQUEST, signal);
    await client.models3d.estimateCost(REQUEST, signal);
    expect(sent.map((r) => r.path)).toEqual(["/v1/images/generations", "/v1/images/cost", "/v1/videos/cost", "/v1/models3d/cost"]);
    const stopped = AbortSignal.abort();
    for (const family of [client.images, client.videos, client.models3d]) {
      await expect(family.estimateCost(REQUEST, stopped)).rejects.toMatchObject({ name: "AbortError" });
    }
    expect(sent).toHaveLength(4);
  });

  it("end one request sooner than the client would, by a job's `requestTimeoutMs` too", async () => {
    const server = createServer(() => {}).listen(0, "127.0.0.1"); // takes a request and never answers
    servers.push(server);
    await new Promise((resolve) => server.once("listening", resolve));
    const client = new LiteGenClient({ baseUrl: `http://127.0.0.1:${(server.address() as AddressInfo).port}`, timeoutMs: 5_000 });
    const started = Date.now();
    await Promise.all([
      expect(client.images.generate(REQUEST, { timeoutMs: 100 })).rejects.toThrow(/100 ms.*`timeoutMs`/),
      expect(client.images.estimateCost(REQUEST, { timeoutMs: 100 })).rejects.toBeInstanceOf(LiteGenTimeoutError),
      expect(client.videos.generate(REQUEST, { requestTimeoutMs: 100 }).submitted).rejects.toThrow(/100 ms.*`requestTimeoutMs`/),
      expect(client.models3d.generate(REQUEST, { requestTimeoutMs: 100 }).submitted).rejects.toBeInstanceOf(LiteGenTimeoutError),
    ]);
    expect(Date.now() - started).toBeLessThan(2_000);
  });

  it("reach a real server as the bytes it reads", async () => {
    const seen: string[] = [];
    const server = createServer((req, res) => {
      seen.push(...["x-litegen-end-user", "x-litegen-tags"].map((name) => Buffer.from(String(req.headers[name]), "latin1").toString("utf8")));
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify(IMAGE));
    }).listen(0, "127.0.0.1");
    servers.push(server);
    await new Promise((resolve) => server.once("listening", resolve));
    const client = new LiteGenClient({ baseUrl: `http://127.0.0.1:${(server.address() as AddressInfo).port}` });
    await client.images.generate(REQUEST, { endUser: "李雷", tags: ["été", "ß"] });
    expect(seen).toEqual(["李雷", "été,ß"]);
  });
});
