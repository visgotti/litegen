import { afterEach, describe, expect, expectTypeOf, it, vi } from "vitest";
import { LiteGenClient, LiteGenConnectionError, LiteGenError, LiteGenTimeoutError, type LiteGenClientOptions, type VideoGenerationResponse } from "../src";
import { json, noAnswer, refusal, scripted, type Scripted } from "./scripted";

const REQUEST = { model: "m", prompt: "x" };
const JOB = { id: "litegen-vid-1", status: "completed", progress: 100, created: 1, model: "m", provider: "p" };

afterEach(() => void vi.unstubAllEnvs());

/** The address and the credentials of a client's request. */
async function asked(opts: LiteGenClientOptions) {
  let url = "";
  const headers = await new Promise<Headers>((resolve) => {
    const fetchImpl = (async (input: string, init: RequestInit) => {
      url = input;
      resolve(new Headers(init.headers));
      return json({});
    }) as unknown as typeof fetch;
    void new LiteGenClient({ ...opts, fetch: fetchImpl }).health.live();
  });
  return { url, bearer: headers.get("authorization") };
}

describe("a client given neither key nor address", () => {
  it("reads LITEGEN_API_KEY and LITEGEN_BASE_URL", async () => {
    vi.stubEnv("LITEGEN_API_KEY", "sk_live_env");
    vi.stubEnv("LITEGEN_BASE_URL", "https://gateway.example/api/");
    expect(await asked({})).toEqual({ url: "https://gateway.example/api/health/live", bearer: "Bearer sk_live_env" });
    expect(await asked({ apiKey: "sk_live_given", baseUrl: "http://here:4000" })).toEqual({ url: "http://here:4000/health/live", bearer: "Bearer sk_live_given" });
  });

  it("sends nobody's key beside a person's session, for which the server would act instead", async () => {
    vi.stubEnv("LITEGEN_API_KEY", "sk_live_env");
    const session: LiteGenClientOptions[] = [
      { getAuthToken: () => undefined },
      { getCsrfToken: async () => "t" },
      { defaultHeaders: { cookie: "theme=dark; litegen_session=s-1" } },
    ];
    for (const opts of session) expect((await asked(opts)).bearer).toBeNull();
    expect((await asked({ defaultHeaders: { Cookie: "proxy=1; old_litegen_session=s" } })).bearer).toBe("Bearer sk_live_env");
    expect((await asked({ ...session[2], apiKey: "sk_live_given" })).bearer).toBe("Bearer sk_live_given");
  });

  it("reads neither when it is given one that is empty: a page's own origin, and nobody's key", async () => {
    vi.stubEnv("LITEGEN_API_KEY", "sk_live_env");
    vi.stubEnv("LITEGEN_BASE_URL", "https://gateway.example/api");
    expect(await asked({ baseUrl: "", apiKey: "" })).toEqual({ url: "/health/live", bearer: null });
    vi.stubEnv("LITEGEN_API_KEY", "");
    vi.stubEnv("LITEGEN_BASE_URL", "");
    expect(await asked({})).toEqual({ url: "http://localhost:4000/health/live", bearer: null });
  });

  it("works where there is no environment, and where it may not be read", async () => {
    const real = globalThis.process;
    try {
      for (const process of [undefined, {}, Object.defineProperty({}, "env", { get: () => { throw new Error("Requires env access"); } })]) {
        vi.stubGlobal("process", process);
        expect(await asked({})).toEqual({ url: "http://localhost:4000/health/live", bearer: null });
      }
    } finally {
      vi.stubGlobal("process", real);
    }
  });
});

it.each(["http://gw", "http://gw/", "http://gw/v1", "http://gw/v1/"])("takes its address as OpenAI's SDK is given one: %s", async (baseUrl) => {
  expect((await asked({ baseUrl })).url).toBe("http://gw/health/live");
  expect((await asked({ baseUrl: `${baseUrl.replace("gw", "gw/api")}` })).url).toBe("http://gw/api/health/live");
});

describe("a server that can't be reached", () => {
  const client = (answer: Scripted) => new LiteGenClient({ baseUrl: "http://gw:4000", fetch: scripted(answer).fetch, maxRetries: 0 });

  it("is a LiteGenError that names the address and why, and keeps what `fetch` threw", async () => {
    const thrown = noAnswer("connect ECONNREFUSED 127.0.0.1:4000");
    const err = await client(thrown).models.list().catch((e: unknown) => e);
    expect(err).toBeInstanceOf(LiteGenConnectionError);
    expect(err).toBeInstanceOf(LiteGenError);
    expect(err).toMatchObject({ name: "LiteGenConnectionError", cause: thrown });
    expect((err as Error).message).toContain("http://gw:4000");
    expect((err as Error).message).toContain("ECONNREFUSED");
    expect((err as Error).message).toContain("`baseUrl`");
  });

  it.each([
    // A browser says no more than this, and Node names localhost's two addresses in an error without a message.
    [new TypeError("Failed to fetch"), "Failed to fetch"],
    [new TypeError("fetch failed", { cause: Object.assign(new AggregateError([]), { code: "ECONNREFUSED" }) }), "ECONNREFUSED"],
  ])("says what the runtime does: %s", async (thrown, words) => {
    expect(((await client(thrown).models.list().catch((e: unknown) => e)) as Error).message).toContain(words);
  });

  it("is one that broke off in the middle of its answer too", async () => {
    const broken = new TypeError("terminated");
    const err = await client(() => new Response(new ReadableStream({ pull: (body) => body.error(broken) }))).keys.get("k1").catch((e: unknown) => e);
    expect(err).toBeInstanceOf(LiteGenConnectionError);
    expect(err).toMatchObject({ cause: broken, message: expect.stringContaining("terminated") });
  });

  it("isn't a mistake in the program, nor an answer that isn't JSON", async () => {
    await expect(new LiteGenClient({ fetch: scripted(json({})).fetch }).images.generate(REQUEST, { headers: { "x-name": "李雷" } })).rejects.not.toBeInstanceOf(LiteGenConnectionError);
    await expect(client(new Response("<html>")).keys.get("k1")).rejects.toBeInstanceOf(SyntaxError);
  });
});

describe("a request that takes longer than it may", () => {
  const hangs: Scripted = (_sent, init) => new Promise((_, reject) => init.signal!.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError"))));
  const messageOf = async (call: (c: LiteGenClient) => PromiseLike<unknown>, opts: LiteGenClientOptions = {}) => {
    const err = await Promise.resolve(call(new LiteGenClient({ fetch: scripted(hangs).fetch, timeoutMs: 40, ...opts }))).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(LiteGenTimeoutError);
    return (err as Error).message;
  };

  it("says how long it waited, and which option waits longer", async () => {
    expect(await messageOf((c) => c.models.list())).toMatch(/40 ms.*`timeoutMs`/);
    expect(await messageOf((c) => c.models.list())).not.toMatch(/billed/);
    expect(await messageOf((c) => c.generations.downloadAsset("g1", 0))).toMatch(/40 ms.*`timeoutMs`/);
  });

  it("says of a file that breaks off that no more of it came", async () => {
    const begins: Scripted = (_sent, init) => new Response(new ReadableStream({
      start(body) {
        body.enqueue(new Uint8Array(10));
        init.signal!.addEventListener("abort", () => body.error(new DOMException("aborted", "AbortError")));
      },
    }));
    const client = new LiteGenClient({ fetch: scripted(begins).fetch, timeoutMs: 40 });
    await expect(client.generations.downloadAsset("g1", 0)).rejects.toThrow(/no more .*40 ms.*`timeoutMs`/);
  });

  it("may take as long as it likes when `timeoutMs` is without end", async () => {
    const slow: Scripted = (_sent, init) => new Promise((resolve, reject) => {
      init.signal!.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")));
      setTimeout(() => resolve(json({ status: "ok" })), 30);
    });
    expect(await new LiteGenClient({ fetch: scripted(slow).fetch, timeoutMs: Infinity }).health.live()).toEqual({ status: "ok" });
  });

  it("says of a billed one that it may be made all the same", async () => {
    for (const call of [(c: LiteGenClient) => c.images.generate(REQUEST), (c: LiteGenClient) => c.videos.generate(REQUEST).submitted]) {
      expect(await messageOf(call)).toMatch(/may still .*billed/);
    }
  });
});

describe("a job is a promise like any other", () => {
  const job = (...answers: Scripted[]) => new LiteGenClient({ fetch: scripted(...answers).fetch }).videos.generate(REQUEST, { intervalMs: 1 });

  it("with `catch` and `finally`", async () => {
    const refused = refusal(400, "prompt_required");
    expect(await job(refused).catch((e: { code: string }) => e.code)).toBe("prompt_required");
    let ended = 0;
    await expect(job(refused).finally(() => void ended++)).rejects.toMatchObject({ code: "prompt_required" });
    expect((await job(json(JOB)).finally(() => void ended++)).status).toBe("completed");
    expect(ended).toBe(2);
  });

  it("that a function which wants a promise takes", async () => {
    const wants = <T>(promise: Promise<T>) => promise;
    expectTypeOf(wants(job(json(JOB)))).resolves.toEqualTypeOf<VideoGenerationResponse>();
    expect((await wants(job(json(JOB)))).id).toBe(JOB.id);
  });

  it("polled once however many wait for it, and again after a wait that ran out", async () => {
    const processing = json({ ...JOB, status: "processing", progress: 50 });
    const { fetch, sent } = scripted(processing, processing, processing, json(JOB));
    const running = new LiteGenClient({ fetch }).videos.generate(REQUEST, { intervalMs: 5 });
    const ends = await Promise.all([running, running.then((v) => v), running.catch(() => undefined), running.finally(() => {})]);
    expect(ends.map((v) => v?.status)).toEqual(Array(4).fill("completed"));
    expect(sent).toHaveLength(4);

    const late = scripted(...Array<Response>(4).fill(processing), json(JOB));
    const impatient = new LiteGenClient({ fetch: late.fetch }).videos.generate(REQUEST, { intervalMs: 30, timeoutMs: 40 });
    await expect(impatient).rejects.toMatchObject({ name: "LiteGenPollingTimeoutError" });
    expect((await impatient.catch(() => impatient)).status).toBe("completed");
  });
});
