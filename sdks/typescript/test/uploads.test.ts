import { createReadStream } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, expectTypeOf, it, vi } from "vitest";
import { LiteGenClient } from "../src/client";
import type { ReferenceImage, SourceRef, Upload, UploadLink } from "../src";

const LINK: UploadLink = {
  id: "0b9c",
  object: "upload",
  // The server's public address, which this client may not reach it by.
  upload_url: "https://public.example/api/v1/uploads/0b9c?owner=app%3Aa1&expires=1798048000&signature=ab_c-d",
  upload_url_expires_at: "2026-12-23T16:20:00Z",
  max_bytes: 268435456,
};
const UPLOAD: Upload = {
  id: "0b9c",
  object: "upload",
  kind: "image",
  content_type: "image/png",
  format: "png",
  size_bytes: 4,
  width: 1,
  height: 1,
  expires_at: "2026-12-24T16:05:00Z",
  reference: { type: "upload", value: "0b9c" },
};

/** A client whose server answers with `answers`, in turn, and what it was sent. */
function client(...answers: unknown[]) {
  const sent: Array<{ url: string; init: RequestInit }> = [];
  const fetchImpl = vi.fn(async (url: string, init: RequestInit) => {
    sent.push({ url: String(url), init });
    return new Response(JSON.stringify(answers[sent.length - 1]), { status: 201, headers: { "content-type": "application/json" } });
  });
  const litegen = new LiteGenClient({ baseUrl: "https://litegen.test", apiKey: "sk_test", fetch: fetchImpl as unknown as typeof fetch });
  return { litegen, sent };
}

describe("client.uploads", () => {
  it("send makes a link and puts the raw file on it, at the address this client uses", async () => {
    const { litegen, sent } = client(LINK, UPLOAD);
    const file = new Uint8Array([1, 2, 3, 4]);
    expect(await litegen.uploads.send(file)).toEqual(UPLOAD);
    expect(sent.map((s) => [s.init.method, s.url])).toEqual([
      ["POST", "https://litegen.test/v1/uploads"],
      ["PUT", "https://litegen.test/v1/uploads/0b9c?owner=app%3Aa1&expires=1798048000&signature=ab_c-d"],
    ]);
    expect(sent[1]?.init.body).toBe(file);
    expect((sent[1]?.init.headers as Record<string, string>)["Content-Type"]).toBe("application/octet-stream");
  });

  it("create and put are the two steps apart, for a file sent from elsewhere", async () => {
    const { litegen, sent } = client(LINK, UPLOAD);
    const link = await litegen.uploads.create();
    expect(link).toEqual(LINK);
    expect(await litegen.uploads.put(link, new Blob(["file"]))).toEqual(UPLOAD);
    expect(sent).toHaveLength(2);
  });

  it("takes a file's content, and refuses its name before anything is sent", async () => {
    // Without types nobody else says so: the name would go out as the file, and only the picture made with it would fail.
    const wrong: Array<[string, unknown]> = [
      ["a path, as Python takes one", "photo.png"],
      ["a stream, as OpenAI's client takes one", createReadStream(fileURLToPath(import.meta.url))],
      ["nothing", undefined],
      ["a URL", new URL("file:///photo.png")],
    ];
    for (const [what, file] of wrong) {
      const { litegen, sent } = client(LINK, UPLOAD);
      for (const call of [() => litegen.uploads.send(file as Blob), () => litegen.uploads.put(LINK, file as Blob)]) {
        const err = await call().then(() => expect.fail(`${what} was sent`), (e: unknown) => e as Error);
        expect(err, what).toBeInstanceOf(TypeError);
        expect(err.message, what).toContain("await readFile(");
      }
      expect(sent, what).toEqual([]);
    }
    for (const file of [new Blob(["x"]), new Uint8Array(1), new ArrayBuffer(1), Buffer.from("x"), new DataView(new ArrayBuffer(1))]) {
      expect(await client(LINK, UPLOAD).litegen.uploads.send(file)).toEqual(UPLOAD);
    }
  });

  it("an upload's reference is an input as it stands", () => {
    expectTypeOf({ ...UPLOAD.reference, role: "init" }).toMatchTypeOf<ReferenceImage>();
    expectTypeOf(UPLOAD.reference).toMatchTypeOf<SourceRef>();
  });
});
