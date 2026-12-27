import { createHash, createHmac } from "node:crypto";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import ts from "typescript";
import { describe, expect, it, vi } from "vitest";
import { verifyWebhook } from "../src";

interface Case {
  name: string;
  body: string;
  signature: string;
  api_key: string;
  valid: boolean;
}

// The same cases as the Python SDK's test, so the two can't disagree.
const { cases } = JSON.parse(readFileSync(new URL("../../webhook-signatures.json", import.meta.url), "utf8")) as { cases: Case[] };

describe("verifyWebhook", () => {
  it.each(cases)("$name", async ({ body, signature, api_key, valid }) => {
    expect(await verifyWebhook(body, signature, api_key)).toBe(valid);
    const bytes = new TextEncoder().encode(body);
    expect(await verifyWebhook(bytes, signature, api_key)).toBe(valid);
    // A view into a larger buffer, as Node's body parsers hand out.
    const pooled = new Uint8Array(bytes.length + 8).fill(120);
    pooled.set(bytes, 4);
    expect(await verifyWebhook(pooled.subarray(4, 4 + bytes.length), signature, api_key)).toBe(valid);
  });

  it("takes what `headers.get` and Node's `req.headers` give when the header isn't there", async () => {
    expect(await verifyWebhook("{}", null, "sk_live_example")).toBe(false);
    expect(await verifyWebhook("{}", undefined, "sk_live_example")).toBe(false);
  });

  it.each([
    ["{}, as Express 4 has it without a body", {}],
    ["undefined, as Express 5 has it without a body", undefined],
    ["null", null],
    ["what a JSON parser made", { id: "litegen-vid-1" }],
    ["a number", 7],
  ])("is false for a body that is no text or bytes: %s", async (_what, body) => {
    expect(await verifyWebhook(body as never, sign("{}", "sk_live_example"), "sk_live_example")).toBe(false);
  });

  it("knows bytes made in another realm, as test runners and edge runtimes hand them out", async () => {
    const body = runInNewContext("new Uint8Array([123, 125]).buffer") as ArrayBuffer;
    expect(body instanceof ArrayBuffer).toBe(false);
    expect(await verifyWebhook(body, sign("{}", "sk_live_example"), "sk_live_example")).toBe(true);
  });

  it("is false without an API key, though anybody can sign for an empty one", async () => {
    for (const none of ["", undefined]) expect(await verifyWebhook("{}", sign("{}", ""), none as string)).toBe(false);
  });
});

/** The signature litegen sends with `body` for this key. */
function sign(body: string, apiKey: string): string {
  const secret = createHash("sha256").update(apiKey).digest("hex");
  return `sha256=${createHmac("sha256", secret).update(body).digest("hex")}`;
}

describe.each([
  ["README.md", "../README.md"],
  ["verifyWebhook's own comment", "../src/webhooks.ts"],
])("the Express handler in %s", (_where, file) => {
  type Handler = (req: object, res: object, next: (err: unknown) => void) => Promise<unknown>;
  const [, shown] = /```ts\n([^`]*app\.post\([^`]*)```/.exec(readFileSync(new URL(file, import.meta.url), "utf8").replace(/^ \* ?/gm, ""))!;
  const code = ts.transpileModule(shown!.replace(/^import .*$/m, "").replace("*\\/*", "*/*"), { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText;

  /** What the handler does with a request, called as Express 4 calls it: nobody waits for its promise. */
  async function answer(body: unknown, signature: string) {
    let handler!: Handler;
    const app = { post: (_path: string, _parser: unknown, h: Handler) => (handler = h) };
    new Function("app", "express", "verifyWebhook", "process", code)(app, { raw: () => {} }, verifyWebhook, { env: { LITEGEN_API_KEY: "sk_live_example" } });
    const [sendStatus, next] = [vi.fn(), vi.fn()];
    await handler({ body, header: () => signature }, { sendStatus }, next);
    return { status: sendStatus.mock.calls[0]?.[0] as number | undefined, passedOn: next.mock.calls[0]?.[0] as unknown };
  }

  it("takes a genuine webhook and refuses any other", async () => {
    const body = Buffer.from('{"id":"litegen-vid-1"}');
    expect(await answer(body, sign(String(body), "sk_live_example"))).toEqual({ status: 204, passedOn: undefined });
    expect(await answer(body, sign(String(body), "sk_live_other"))).toEqual({ status: 401, passedOn: undefined });
  });

  it("leaves no rejection behind, which would end the process, whatever the body is", async () => {
    for (const body of [{}, undefined, { id: 1 }]) expect((await answer(body, sign("{}", "sk_live_example"))).status).toBe(401);
    expect(await answer(Buffer.from("not JSON"), sign("not JSON", "sk_live_example"))).toEqual({ status: undefined, passedOn: expect.any(SyntaxError) });
  });
});
