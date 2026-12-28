import type { RequestListener } from "node:http";
import { describe, expect, it } from "vitest";
import { LiteGenAPIError, LiteGenClient, LiteGenConnectionError, LiteGenError } from "../src";
import { json, scripted, serve } from "./scripted";

const REQUEST = { model: "m", prompt: "x" };
const apiKey = "sk_live_test";

const thrownBy = (call: PromiseLike<unknown>) => Promise.resolve(call).then((r) => expect.fail(`it should have thrown, not given ${JSON.stringify(r)}`), (e: unknown) => e as Error);

/** litegen behind `/api`, as far as these tests need it: it wants its key, and has the routes they call. */
const gateway: RequestListener = (req, res) => {
  const say = (status: number, body: unknown) => (res.writeHead(status, { "content-type": "application/json" }), void res.end(JSON.stringify(body)));
  const refuse = (status: number, code: string, message: string) => say(status, { error: { type: "api_error", code, message } });
  const path = req.url!.split("?")[0];
  if (path === "/api/health/live") return say(200, { status: "ok" });
  if (req.headers.authorization !== `Bearer ${apiKey}`) return refuse(401, "authentication_error", "Missing API key.");
  if (path === "/api/v1/models") return say(200, { data: [{ id: "m" }] });
  if (path === "/api/v1/images/generations") return req.method === "POST" ? say(200, { id: "img-1", data: [] }) : refuse(405, "method_not_allowed", "It doesn't take GET.");
  return refuse(404, "key_not_found", "No such key.");
};
/** What a proxy does with whoever comes to its old address. */
const sendsOn = (status: number, to: string): RequestListener => (req, res) => void res.writeHead(status, { location: to + req.url }).end();

describe("an address that sends every request on to another", () => {
  it.each([301, 302, 307, 308])("is an error that names the one to set, since a request loses its key on the way: %i", async (status) => {
    const real = `${await serve(gateway)}/api`;
    const client = new LiteGenClient({ baseUrl: await serve(sendsOn(status, real)), apiKey });
    for (const call of [() => client.models.list({ provider: "mock" }), () => client.images.generate(REQUEST)]) {
      const err = (await thrownBy(call())) as LiteGenAPIError;
      expect(err).toBeInstanceOf(LiteGenAPIError);
      expect(err.message).toContain(`set \`baseUrl\` to ${real} `);
      expect(err.message).not.toMatch(/^Missing API key/);
      // What the other address said is all there.
      expect([401, 405]).toContain(err.status);
      expect(err.message).toContain((err.body as { error: { message: string } }).error.message);
    }
  });

  it("goes on working where nothing gets lost", async () => {
    const server = await serve((req, res) => (req.url!.startsWith("/old/") ? sendsOn(308, "")({ ...req, url: req.url!.replace("/old/", "/api/") } as typeof req, res) : gateway(req, res)));
    const elsewhere = new LiteGenClient({ baseUrl: await serve(sendsOn(308, `${server}/api`)), apiKey });
    expect(await elsewhere.health.live()).toEqual({ status: "ok" });
    // On its own origin a request keeps its key, and a true refusal stays what it is.
    const client = new LiteGenClient({ baseUrl: `${server}/old`, apiKey });
    expect(await client.models.list()).toEqual([{ id: "m" }]);
    expect((await client.images.generate(REQUEST)).id).toBe("img-1");
    expect(await thrownBy(client.keys.get("k1"))).toMatchObject({ status: 404, code: "key_not_found", message: "No such key." });
  });

  it("says so on its own origin too, where the redirect made a GET of a POST", async () => {
    const server = await serve((req, res) => (req.url!.startsWith("/old/") ? sendsOn(301, "")({ ...req, url: req.url!.replace("/old/", "/api/") } as typeof req, res) : gateway(req, res)));
    const err = await thrownBy(new LiteGenClient({ baseUrl: `${server}/old`, apiKey }).images.generate(REQUEST));
    expect(err).toMatchObject({ status: 405 });
    expect(err.message).toContain(`set \`baseUrl\` to ${server}/api `);
  });

  it("isn't blamed for the bucket's own refusal, where a file's download is sent to on purpose", async () => {
    const bucket = await serve((_req, res) => void res.writeHead(404, { "content-type": "application/xml" }).end("<Code>NoSuchKey</Code>"));
    const client = new LiteGenClient({ baseUrl: await serve((_req, res) => void res.writeHead(307, { location: `${bucket}/a/file.png?signature=s` }).end()), apiKey });
    expect((await thrownBy(client.generations.downloadAsset("g1", 0))).message).toBe("<Code>NoSuchKey</Code>");
  });
});

describe("an address that answers with a web page", () => {
  const PAGE = '<!doctype html><html><body><div id="root"></div></body></html>';
  /** A web app's server: its page for whatever is asked. */
  const app: RequestListener = (_req, res) => void res.writeHead(200, { "content-type": "text/html; charset=utf-8" }).end(PAGE);
  const reads: Array<[string, (c: LiteGenClient) => PromiseLike<unknown>]> = [
    ["models.list", (c) => c.models.list()],
    ["generations.list", (c) => c.generations.list()],
    ["going through a list", async (c) => { for await (const row of c.generations.list()) return row; }],
    ["keys.list", (c) => c.keys.list()],
    ["keys.current", (c) => c.keys.current()],
    ["images.generate", (c) => c.images.generate(REQUEST)],
    ["images.waitForCompletion", (c) => c.images.waitForCompletion("i1", { intervalMs: 1 })],
    ["health.live", (c) => c.health.live()],
    ["logs.exportCsv", (c) => c.logs.exportCsv()],
    ["audit.exportCsv", (c) => c.audit.exportCsv()],
  ];

  it.each(reads)("is an error of litegen's that says so, and isn't asked again: %s", async (_name, read) => {
    let asked = 0;
    const baseUrl = await serve((req, res) => (asked++, app(req, res)));
    const err = await thrownBy(read(new LiteGenClient({ baseUrl, apiKey, maxRetries: 3 })));
    expect(err).toBeInstanceOf(LiteGenError);
    expect(err).not.toBeInstanceOf(LiteGenConnectionError);
    expect(err.message).toContain(`${baseUrl} (\`baseUrl\`)`);
    expect(err.message).toMatch(/web page.*dashboard's.*\/api/);
    expect(asked).toBe(1);
  });

  it.each([
    ["a page's server, which takes no POST", 405, ""],
    ["a proxy, which has no such page", 404, "<html><h1>404</h1></html>"],
  ])("is told by a refusal that isn't litegen's too: %s", async (_who, status, body) => {
    const baseUrl = await serve((_req, res) => void res.writeHead(status, { "content-type": "text/html" }).end(body));
    const err = (await thrownBy(new LiteGenClient({ baseUrl, apiKey }).images.generate(REQUEST))) as LiteGenAPIError;
    expect(err).toBeInstanceOf(LiteGenAPIError);
    expect(err).toMatchObject({ status, code: String(status) });
    expect(err.message).toMatch(new RegExp(`^HTTP ${status} `));
    expect(err.message).toContain(`${baseUrl} (\`baseUrl\`)`);
    expect(err.message).toMatch(/dashboard's.*\/api/);
    const ours = new LiteGenClient({ fetch: scripted(json({ error: { type: "not_found", code: "key_not_found", message: "No such key." } }, 404)).fetch });
    expect((await thrownBy(ours.keys.get("k1"))).message).toBe("No such key.");
  });

  it("is named by where it is when a redirect led there", async () => {
    const login = await serve(app);
    const err = await thrownBy(new LiteGenClient({ baseUrl: await serve((_req, res) => void res.writeHead(302, { location: `${login}/login` }).end()), apiKey }).models.list());
    expect(err.message).toMatch(/web page/);
    expect(err.message).toContain(`${login}/login`);
  });

  it("is told from other text that isn't JSON, which is shown", async () => {
    const err = await thrownBy(new LiteGenClient({ baseUrl: await serve((_req, res) => void res.end("It works!")), apiKey }).models.list());
    expect(err).toBeInstanceOf(LiteGenError);
    expect(err.message).toMatch(/It works!/);
    expect(err.message).not.toMatch(/web page/);
    expect(err.cause).toBeInstanceOf(SyntaxError);
  });

  it("is a file like any other where a file is asked for, and no answer at all stays none", async () => {
    const client = new LiteGenClient({ baseUrl: await serve(app), apiKey });
    expect(await (await client.generations.downloadAsset("g1", 0)).text()).toBe(PAGE);
    expect(await (await client.models3d.convert(new Uint8Array(8), { from: "glb", to: "stl" })).blob.text()).toBe(PAGE);
    expect(await new LiteGenClient({ baseUrl: await serve((_req, res) => void res.writeHead(204).end()) }).auth.logout()).toBeUndefined();
    const csv = "id,model\n";
    const file = await new LiteGenClient({ fetch: scripted(new Response(csv, { headers: { "content-type": "text/csv" } })).fetch }).logs.exportCsv();
    expect(await file.text()).toBe(csv);
    expect(await new LiteGenClient({ fetch: scripted(json(null)).fetch }).keys.get("k1")).toBeNull();
  });
});
