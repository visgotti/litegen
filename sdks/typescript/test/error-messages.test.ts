import { describe, expect, it } from "vitest";
import { LiteGenAPIError, LiteGenClient } from "../src";

/** The error a client throws for `res`. HTTP/2 carries no status text, so there is none unless a case gives one. */
async function thrownFor(res: Response): Promise<LiteGenAPIError> {
  const client = new LiteGenClient({ fetch: async () => res });
  const err = await client.keys.list().catch((e: unknown) => e);
  expect(err).toBeInstanceOf(LiteGenAPIError);
  return err as LiteGenAPIError;
}

const answer = (status: number, body: string | null, type?: string, statusText = "") =>
  new Response(body, { status, statusText, headers: type ? { "content-type": type } : {} });

describe("an error's message is never empty", () => {
  it("is the body's text when that is what the server sent", async () => {
    const said = "Failed to deserialize the JSON body into the target type: weight: invalid type: string \"2\", expected u32";
    const err = await thrownFor(answer(422, said, "text/plain; charset=utf-8"));
    expect(err.message).toBe(said);
    expect([err.status, err.type, err.code]).toEqual([422, "http_error", "422"]);
  });

  it.each([
    ["no body", answer(502, null), "HTTP 502"],
    ["no body, over HTTP/1.1", answer(502, null, undefined, "Bad Gateway"), "HTTP 502 Bad Gateway"],
    ["a proxy's web page", answer(504, "<html><h1>504</h1></html>", "text/html"), "HTTP 504"],
    ["a blank body", answer(500, " \n", "text/plain"), "HTTP 500"],
  ])("names the status for %s", async (_what, res, message) => {
    expect((await thrownFor(res)).message).toBe(message);
  });

  it.each(['{"detail":"x"}', '{"error":{"code":"internal"}}', '{"error":"a string"}', "null"])("shows JSON it has no message in: %s", async (body) => {
    expect((await thrownFor(answer(500, body, "application/json"))).message).toBe(body);
  });

  it("is cut when the text is long", async () => {
    expect((await thrownFor(answer(500, "x".repeat(5000), "text/plain"))).message).toBe(`${"x".repeat(500)}…`);
  });

  it("stays the server's own when it sent one", async () => {
    const err = await thrownFor(answer(404, '{"error":{"message":"no such key","type":"not_found","code":"key_not_found"}}', "application/json"));
    expect([err.message, err.type, err.code]).toEqual(["no such key", "not_found", "key_not_found"]);
  });
});

describe("a proxy that gave up before litegen did", () => {
  const thrownBy = async (res: Response, call: (c: LiteGenClient) => PromiseLike<unknown>) =>
    (await Promise.resolve(call(new LiteGenClient({ fetch: async () => res, maxRetries: 0 }))).catch((e: unknown) => e)) as LiteGenAPIError;
  const picture = (c: LiteGenClient) => c.images.generate({ model: "m", prompt: "x" });

  it.each([502, 504, 524])("may have passed on what is billed, which is said: %i", async (status) => {
    const page = () => answer(status, "<html><h1>Gave up</h1></html>", "text/html");
    const err = await thrownBy(page(), picture);
    expect(err).toMatchObject({ status, code: String(status) });
    expect(err.message).toBe(`HTTP ${status}. If the request arrived, it may still be made there, and billed: its row is in \`logs.list()\`.`);
    expect((await thrownBy(page(), (c) => c.keys.get("k1"))).message).toBe(`HTTP ${status}`);
  });

  it("isn't litegen itself, which says what became of the request, nor one that passes nothing on", async () => {
    const own = answer(504, '{"error":{"message":"fal did not answer in time","type":"vendor_error","code":"vendor_timeout"}}', "application/json");
    expect((await thrownBy(own, picture)).message).toBe("fal did not answer in time");
    expect((await thrownBy(answer(503, "", "text/plain"), picture)).message).toBe("HTTP 503");
  });
});
