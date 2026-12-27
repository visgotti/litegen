import { describe, expect, expectTypeOf, it } from "vitest";
import { LiteGenAPIError, LiteGenClient, isAccepted, readResponseMeta, type ImageGenerationState, type ImageResult } from "../src";
import { json, refusal, scripted } from "./scripted";

const REQUEST = { model: "bfl/flux-pro-1.1", prompt: "a lighthouse" };
const ACCEPTED = { id: "litegen-img-1", object: "image.generation", status: "processing", model: "bfl/flux-pro-1.1", created: 1 };
const RUNNING = { id: "litegen-img-1", status: "processing", progress: 40, model: "bfl/flux-pro-1.1", provider: "bfl", created: 1, data: [] };
const DONE = { ...RUNNING, status: "completed", progress: 100, data: [{ index: 0, url: "https://gw/a.png", content_type: "image/png" }] };

describe("an image that comes later", () => {
  it("is waited for by its id, and is a picture like any other", async () => {
    const { fetch, sent } = scripted(json(ACCEPTED, 202), json(RUNNING), json(DONE));
    const client = new LiteGenClient({ fetch });
    const r = await client.images.submit(REQUEST);
    const image = isAccepted(r) ? await client.images.waitForCompletion(r.id, { intervalMs: 1 }) : r;
    expectTypeOf(image.data[0]).toEqualTypeOf<ImageResult | undefined>();
    expect(image.data[0]?.url).toBe("https://gw/a.png");
    expect(sent.map((s) => `${s.method} ${s.path}`)).toEqual(["POST /v1/images/generations", "GET /v1/images/litegen-img-1", "GET /v1/images/litegen-img-1"]);
  });

  it("tells how far it is", async () => {
    const client = new LiteGenClient({ fetch: scripted(json(RUNNING), json(DONE)).fetch });
    const progress: number[] = [];
    for await (const update of client.images.poll("litegen-img-1", { intervalMs: 1 })) {
      expectTypeOf(update).toEqualTypeOf<ImageGenerationState>();
      progress.push(update.progress);
    }
    expect(progress).toEqual([40, 100]);
  });

  it("is resolved to when it failed too, with the reason", async () => {
    const failed = { ...RUNNING, status: "failed", error: "content policy" };
    const { fetch, sent } = scripted(json(failed));
    const client = new LiteGenClient({ fetch });
    const image = await client.images.waitForCompletion("a/b");
    expect([image.status, image.error, image.data]).toEqual(["failed", "content policy", []]);
    expect((await client.images.getStatus("a/b")).status).toBe("failed");
    expect(sent.map((s) => s.path)).toEqual(["/v1/images/a%2Fb", "/v1/images/a%2Fb"]);
  });
});

describe("what names a request afterwards", () => {
  it("is on its error: the generation it made, and its own id", async () => {
    const late = refusal(504, "vendor_timeout", { "x-request-id": "req-7" }, { generation_id: "litegen-img-1", status: "processing", retryable: false });
    const err = await new LiteGenClient({ fetch: scripted(late).fetch }).images.generate(REQUEST).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(LiteGenAPIError);
    expect(err).toMatchObject({ generationId: "litegen-img-1", requestId: "req-7", code: "vendor_timeout" });
    const older = await new LiteGenClient({ fetch: scripted(refusal(400, "no")).fetch }).images.generate(REQUEST).catch((e: unknown) => e);
    expect(older).toMatchObject({ generationId: undefined, requestId: undefined });
  });

  it("is on every answer, and the caller's own when it sent one", async () => {
    const seen: Array<string | undefined> = [];
    const { fetch, sent } = scripted((r) => json({}, 200, { "x-request-id": r.headers.get("x-request-id") ?? "req-made" }));
    const client = new LiteGenClient({ fetch, onResponse: (r) => seen.push(r.meta.requestId) });
    await client.images.generate(REQUEST);
    await client.images.generate(REQUEST, { headers: { "X-Request-Id": "order-77" } });
    expect(seen).toEqual(["req-made", "order-77"]);
    expect(sent[1]!.headers.get("x-request-id")).toBe("order-77");
    expect(readResponseMeta(new Headers()).requestId).toBeUndefined();
  });
});
