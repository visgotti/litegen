import { getEventListeners } from "node:events";
import { createServer, type RequestListener, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { afterEach, describe, expect, it } from "vitest";
import { LiteGenAPIError, LiteGenClient, LiteGenPollingTimeoutError, LiteGenTimeoutError } from "../src";

const servers: Server[] = [];
afterEach(() => {
  for (const server of servers.splice(0)) {
    server.closeAllConnections();
    server.close();
  }
});

/** A real server on this machine: these tests are about what `fetch` itself does. */
async function serve(listener: RequestListener): Promise<string> {
  const server = createServer(listener);
  servers.push(server);
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  return `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
}

const answer = (body: unknown): RequestListener => (_req, res) => {
  res.setHeader("content-type", "application/json");
  res.end(JSON.stringify(body));
};

describe("how long a request may take", () => {
  it("lifts the two 300 s limits of Node's own fetch, which no `timeoutMs` reaches", async () => {
    // The slot this Node's own fetch reads: the second one since undici 8 (Node 26).
    const KEY = Symbol.for(`undici.globalDispatcher.${Number.parseInt(process.versions.undici!, 10) >= 8 ? 2 : 1}`);
    void globalThis.Headers; // Node loads its fetch, and the dispatcher, on first use
    const globals = globalThis as unknown as Record<symbol, { dispatch: (options: object, handler: unknown) => boolean }>;
    const node = globals[KEY]!;
    const seen: Record<string, unknown>[] = [];
    // A dispatcher the program set itself, for a corporate proxy, say: requests still go through it.
    globals[KEY] = Object.assign(Object.create(node), {
      dispatch(options: Record<string, unknown>, handler: unknown) {
        seen.push(options);
        return node.dispatch(options, handler);
      },
    });
    try {
      const client = new LiteGenClient({ baseUrl: await serve(answer({ status: "ok" })), timeoutMs: 20 * 60_000 });
      await client.health.live();
    } finally {
      globals[KEY] = node;
    }
    expect(seen.map((o) => [o.path, o.headersTimeout, o.bodyTimeout])).toEqual([["/health/live", 0, 0]]);
  });

  it("counts reading the body, not only waiting for the headers", async () => {
    const baseUrl = await serve((_req, res) => {
      res.setHeader("content-type", "application/json");
      res.write('{"status":'); // and nothing more
    });
    const client = new LiteGenClient({ baseUrl, timeoutMs: 200 });
    await expect(client.health.live()).rejects.toBeInstanceOf(LiteGenTimeoutError);
  });

  it("counts reading an error's body too", async () => {
    const baseUrl = await serve((_req, res) => {
      res.writeHead(502, { "content-type": "application/json" });
      res.write('{"error":');
    });
    const client = new LiteGenClient({ baseUrl, timeoutMs: 200 });
    await expect(client.health.live()).rejects.toBeInstanceOf(LiteGenTimeoutError);
  });

  it("ends a poll at its own timeout though a status read hangs", async () => {
    const baseUrl = await serve(() => {}); // takes the request and never answers
    const client = new LiteGenClient({ baseUrl, timeoutMs: 3_000 });
    const started = Date.now();
    await expect(client.videos.waitForCompletion("v1", { intervalMs: 1, timeoutMs: 300 })).rejects.toBeInstanceOf(LiteGenPollingTimeoutError);
    await expect(client.models3d.waitForCompletion("g1", { intervalMs: 1, timeoutMs: 300 })).rejects.toBeInstanceOf(LiteGenPollingTimeoutError);
    await expect(client.generations.waitForCompletion("g1", { intervalMs: 1, timeoutMs: 300 })).rejects.toBeInstanceOf(LiteGenPollingTimeoutError);
    expect(Date.now() - started).toBeLessThan(2_500);
  });

  it("counts all of an answer that keeps coming, but for a file", async () => {
    const baseUrl = await serve((_req, res) => {
      res.setHeader("content-type", "application/json");
      const more = setInterval(() => res.write(" "), 50);
      res.on("close", () => clearInterval(more));
    });
    await expect(new LiteGenClient({ baseUrl, timeoutMs: 400 }).health.live()).rejects.toBeInstanceOf(LiteGenTimeoutError);
  });

  it("still tells a caller's own abort from a timeout, while the body is read", async () => {
    const baseUrl = await serve((_req, res) => {
      res.setHeader("content-type", "application/json");
      res.write('{"status":');
    });
    const abort = new AbortController();
    setTimeout(() => abort.abort(), 100);
    await expect(new LiteGenClient({ baseUrl }).models.list({}, abort.signal)).rejects.toMatchObject({ name: "AbortError" });
  });
});

describe("how long a file may take to download", () => {
  const downloads: Array<[string, (c: LiteGenClient) => Promise<Blob>]> = [
    ["generations.downloadAsset", (c) => c.generations.downloadAsset("g1", 0)],
    ["generations.downloadSigned", (c) => c.generations.downloadSigned("g1", 0, "?signature=s")],
    ["logs.exportCsv", (c) => c.logs.exportCsv()],
    ["audit.exportCsv", (c) => c.audit.exportCsv()],
  ];

  it("is as long as it needs while its pieces keep coming", async () => {
    // Ten pieces, 1.5 s in all, and never 1 s without one.
    const baseUrl = await serve((_req, res) => {
      res.setHeader("content-type", "video/mp4");
      let sent = 0;
      const more = setInterval(() => {
        res.write(Buffer.alloc(1000, ++sent));
        if (sent === 10) clearInterval(more), res.end();
      }, 150);
    });
    const client = new LiteGenClient({ baseUrl, timeoutMs: 1_000 });
    const files = await Promise.all(downloads.map(([, download]) => download(client)));
    expect(files.map((file) => [file.size, file.type])).toEqual(downloads.map(() => [10_000, "video/mp4"]));
    const bytes = new Uint8Array(await files[0]!.arrayBuffer());
    expect([bytes[0], bytes[9_999]]).toEqual([1, 10]);
  });

  it.each(downloads)("ends when %s hears nothing for `timeoutMs`: before the first byte, or between two pieces", async (_name, download) => {
    const silent = await serve(() => {});
    const stopped = await serve((_req, res) => void res.write("a first piece"));
    for (const baseUrl of [silent, stopped]) {
      const started = Date.now();
      await expect(download(new LiteGenClient({ baseUrl, timeoutMs: 200 }))).rejects.toBeInstanceOf(LiteGenTimeoutError);
      expect(Date.now() - started).toBeLessThan(2_000);
    }
  });
});

describe("an answer whose body breaks off", () => {
  /** Begins an answer with this status and hangs up in the middle of it. */
  const breaksOff = (status: number): RequestListener => (_req, res) => {
    res.writeHead(status, { "content-type": "application/json" });
    res.write('{"id":"v1","sta', () => res.destroy());
  };

  it("is a dropped connection to a poll, which reads the status again", async () => {
    let reads = 0;
    const listeners = [breaksOff(200), breaksOff(503), breaksOff(200), answer({ id: "v1", status: "completed" })];
    const baseUrl = await serve((req, res) => listeners[reads++]!(req, res));
    const done = await new LiteGenClient({ baseUrl }).videos.waitForCompletion("v1", { intervalMs: 1 });
    expect([done.status, reads]).toEqual(["completed", 4]);
  });

  it.each([
    ["Node", new TypeError("terminated")],
    ["Firefox", new DOMException("The operation was aborted.", "AbortError")],
    ["Bun", new TypeError("ECONNRESET: The socket connection was closed unexpectedly.")],
  ])("is one whatever %s calls it", async (_runtime, error) => {
    let reads = 0;
    const fetchImpl = (async () =>
      ++reads === 1
        ? new Response(new ReadableStream({ pull: (body) => body.error(error) }))
        : Response.json({ id: "v1", status: "completed" })) as unknown as typeof fetch;
    const done = await new LiteGenClient({ fetch: fetchImpl }).videos.waitForCompletion("v1", { intervalMs: 1 });
    expect([done.status, reads]).toEqual(["completed", 2]);
  });

  it.each([
    ["Bun", new TypeError("ECONNRESET: The socket connection was closed unexpectedly.")],
    ["Deno", new TypeError("error sending request for url (http://localhost:4000/v1/videos/v1): connection closed before message completed")],
  ])("is no other than one that never came, whatever %s calls that", async (_runtime, error) => {
    let reads = 0;
    const fetchImpl = (async () => {
      if (++reads === 1) throw error;
      return Response.json({ id: "v1", status: "completed" });
    }) as unknown as typeof fetch;
    const done = await new LiteGenClient({ fetch: fetchImpl }).videos.waitForCompletion("v1", { intervalMs: 1 });
    expect([done.status, reads]).toEqual(["completed", 2]);
  });

  it("is not one when it came whole and isn't JSON", async () => {
    let reads = 0;
    const baseUrl = await serve((_req, res) => (reads++, res.end("<html>")));
    await expect(new LiteGenClient({ baseUrl }).videos.waitForCompletion("v1", { intervalMs: 1 })).rejects.toBeInstanceOf(SyntaxError);
    expect(reads).toBe(1);
  });

  it.each([404, 429, 500])("still says %i when that is an error's", async (status) => {
    const seen: number[] = [];
    const client = new LiteGenClient({ baseUrl: await serve(breaksOff(status)), onError: (s) => seen.push(s) });
    const err = await client.keys.list().catch((e: unknown) => e);
    expect(err).toBeInstanceOf(LiteGenAPIError);
    expect(err).toMatchObject({ status, code: String(status), message: expect.stringMatching(`^HTTP ${status} `) });
    expect(seen).toEqual([status]);
  });
});

describe("a caller's AbortSignal", () => {
  it("is left with no listener once the work that watched it is over", async () => {
    // A two-hour poll makes thousands of requests and pauses on one signal.
    let reads = 0;
    const baseUrl = await serve((req, res) => answer({ id: "v1", status: ++reads < 6 ? "processing" : "completed" })(req, res));
    const { signal } = new AbortController();
    const done = await new LiteGenClient({ baseUrl }).videos.waitForCompletion("v1", { intervalMs: 1, signal });
    expect(done.status).toBe("completed");
    expect(getEventListeners(signal, "abort")).toHaveLength(0);
  });
});
