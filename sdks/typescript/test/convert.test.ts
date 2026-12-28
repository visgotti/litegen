import { describe, expect, it, vi } from "vitest";
import { LiteGenAPIError, LiteGenClient } from "../src";

// `models3d.convert` / `models3d.convertFormats` — the standalone mesh
// converter (`/v1/utils/models3d/*`): raw bytes in, raw bytes out, no
// generation and nothing billed.

const GLB = new Uint8Array([0x67, 0x6c, 0x54, 0x46, 2, 0, 0, 0]); // "glTF" magic, version 2

interface Seen {
  url: string;
  method: string;
  contentType: string | null;
  auth: string | null;
  body: unknown;
}

function clientReturning(response: () => Response) {
  const seen: Seen[] = [];
  const fetchImpl = vi.fn(async (url: string, init?: RequestInit) => {
    const headers = new Headers(init?.headers);
    seen.push({
      url: String(url),
      method: init?.method ?? "GET",
      contentType: headers.get("content-type"),
      auth: headers.get("authorization"),
      body: init?.body,
    });
    return response();
  });
  const client = new LiteGenClient({ baseUrl: "https://litegen.test", apiKey: "sk_test", fetch: fetchImpl as unknown as typeof fetch });
  return { client, seen };
}

const objResponse = (headers: Record<string, string> = {}) =>
  new Response("o cube\nv 0.5 -0.5 0.5\n", {
    status: 200,
    headers: { "content-type": "model/obj", ...headers },
  });

describe("models3d.convert", () => {
  it("posts the file as raw bytes, not JSON, with from/to in the query", async () => {
    const { client, seen } = clientReturning(() =>
      objResponse({ "content-disposition": 'attachment; filename="model.obj"' }),
    );
    await client.models3d.convert(GLB, { from: "glb", to: "obj" });
    expect(seen).toHaveLength(1);
    expect(seen[0]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=obj");
    expect(seen[0]!.method).toBe("POST");
    expect(seen[0]!.contentType).toBe("application/octet-stream");
    expect(seen[0]!.auth).toBe("Bearer sk_test");
    // The exact bytes object goes on the wire — never JSON.stringify'd.
    expect(seen[0]!.body).toBe(GLB);
  });

  it("refuses the name of a file in the file's place, before anything is sent", async () => {
    const { client, seen } = clientReturning(() => objResponse());
    for (const input of ["mesh.glb", undefined, { path: "mesh.glb" }]) {
      const err = await client.models3d.convert(input as unknown as Uint8Array, { from: "glb", to: "obj" }).catch((e: unknown) => e as Error);
      expect(err).toBeInstanceOf(TypeError);
      expect((err as Error).message).toContain("await readFile(");
    }
    expect(seen).toEqual([]);
  });

  it("passes units and up axes for unitless containers only when set", async () => {
    const { client, seen } = clientReturning(() => objResponse());
    await client.models3d.convert(GLB, { from: "glb", to: "stl", units: "mm", up: "z" });
    await client.models3d.convert(GLB, { from: "stl", to: "glb", fromUnits: "in", fromUp: "z" });
    await client.models3d.convert(GLB, { from: "glb", to: "fbx", fbxColorSpace: "linear" });
    expect(seen[0]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=stl&units=mm&up=z");
    expect(seen[1]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=stl&to=glb&from_units=in&from_up=z");
    expect(seen[2]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=fbx&fbx_color_space=linear");
  });

  it("passes what to do with KTX2 textures only when set", async () => {
    const { client, seen } = clientReturning(() => objResponse());
    await client.models3d.convert(GLB, { from: "glb", to: "glb", ktx2Textures: "keep" });
    await client.models3d.convert(GLB, { from: "glb", to: "obj", package: "zip", ktx2Textures: "png" });
    await client.models3d.convert(GLB, { from: "glb", to: "gltf" });
    expect(seen[0]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=glb&ktx2_textures=keep");
    expect(seen[1]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=obj&package=zip&ktx2_textures=png");
    expect(seen[2]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=gltf");
  });

  it("passes the FBX and USD light units only when set", async () => {
    const { client, seen } = clientReturning(() => objResponse());
    await client.models3d.convert(GLB, { from: "glb", to: "fbx", fbxLightUnits: "blender" });
    await client.models3d.convert(GLB, { from: "usdz", to: "glb", usdLightUnits: "blender" });
    await client.models3d.convert(GLB, { from: "glb", to: "fbx" });
    expect(seen[0]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=fbx&fbx_light_units=blender");
    expect(seen[1]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=usdz&to=glb&usd_light_units=blender");
    expect(seen[2]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=fbx");
  });

  it("passes the encoding of a written FBX only when set", async () => {
    const { client, seen } = clientReturning(() => objResponse());
    await client.models3d.convert(GLB, { from: "glb", to: "fbx", fbxEncoding: "ascii" });
    await client.models3d.convert(GLB, { from: "glb", to: "fbx" });
    expect(seen[0]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=fbx&fbx_encoding=ascii");
    expect(seen[1]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=fbx");
  });

  it("passes the Collada morph choice only when set", async () => {
    const { client, seen } = clientReturning(() => objResponse());
    await client.models3d.convert(GLB, { from: "glb", to: "dae", daeMorphs: "keep" });
    await client.models3d.convert(GLB, { from: "glb", to: "dae", package: "zip", daeMorphs: "bake" });
    await client.models3d.convert(GLB, { from: "glb", to: "dae" });
    expect(seen[0]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=dae&dae_morphs=keep");
    expect(seen[1]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=dae&package=zip&dae_morphs=bake");
    expect(seen[2]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=dae");
  });

  it("passes the USD choices only when set", async () => {
    const { client, seen } = clientReturning(() => objResponse());
    await client.models3d.convert(GLB, { from: "glb", to: "usdz", usdzRoot: "usdc" });
    await client.models3d.convert(GLB, { from: "glb", to: "usda", usdClips: "all" });
    await client.models3d.convert(GLB, { from: "glb", to: "usdz", usdzRoot: "usda", usdClips: "first" });
    await client.models3d.convert(GLB, { from: "glb", to: "usdc" });
    expect(seen[0]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=usdz&usdz_root=usdc");
    expect(seen[1]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=usda&usd_clips=all");
    expect(seen[2]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=usdz&usdz_root=usda&usd_clips=first");
    expect(seen[3]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=usdc");
  });

  it("hands back what reading the input said", async () => {
    const { client } = clientReturning(() =>
      objResponse({ "x-litegen-conversion-warnings": "material library \"m.mtl\" was not supplied; 2 line and 0 point element(s) were skipped" }),
    );
    const out = await client.models3d.convert(GLB, { from: "obj", to: "glb" });
    expect(out.warnings).toEqual(['material library "m.mtl" was not supplied', "2 line and 0 point element(s) were skipped"]);
    const quiet = await clientReturning(() => objResponse()).client.models3d.convert(GLB, { from: "glb", to: "obj" });
    expect(quiet.warnings).toEqual([]);
  });

  it("hands back the file, its format, the server's file name and what it lost", async () => {
    const { client } = clientReturning(() =>
      objResponse({
        "content-disposition": 'attachment; filename="model.obj"',
        "x-litegen-conversion-losses": "materials,uvs",
      }),
    );
    const out = await client.models3d.convert(GLB, { from: "glb", to: "obj" });
    expect(out.format).toBe("obj");
    expect(out.filename).toBe("model.obj");
    expect(out.losses).toEqual(["materials", "uvs"]);
    expect(out.blob.type).toBe("model/obj");
    expect(await out.blob.text()).toContain("o cube");
  });

  it("reports no losses and builds the name itself when those headers are absent", async () => {
    // A cross-origin response can hide Content-Disposition; losses are only
    // sent when something was lost.
    const { client } = clientReturning(() => objResponse());
    const out = await client.models3d.convert(GLB, { from: "glb", to: "stl" });
    expect(out.losses).toEqual([]);
    expect(out.filename).toBe("model.stl");
  });

  it("passes an unknown loss kind through instead of failing", async () => {
    const { client } = clientReturning(() => objResponse({ "x-litegen-conversion-losses": "uvs,some_future_kind" }));
    const out = await client.models3d.convert(GLB, { from: "glb", to: "obj" });
    expect(out.losses).toEqual(["uvs", "some_future_kind"]);
  });

  it("asks for a zip package and hands the zip back unopened", async () => {
    const zip = new Uint8Array([0x50, 0x4b, 0x03, 0x04]); // "PK\x03\x04"
    const { client, seen } = clientReturning(
      () =>
        new Response(zip, {
          status: 200,
          headers: { "content-type": "application/zip", "content-disposition": 'attachment; filename="model.obj.zip"' },
        }),
    );
    const out = await client.models3d.convert(GLB, { from: "glb", to: "obj", package: "zip" });
    expect(seen[0]!.url).toBe("https://litegen.test/v1/utils/models3d/convert?from=glb&to=obj&package=zip");
    expect(out.blob.type).toBe("application/zip");
    expect(out.filename).toBe("model.obj.zip");
    expect(out.format).toBe("obj");
    expect(new Uint8Array(await out.blob.arrayBuffer())).toEqual(zip);
  });

  it("names a zip model.<to>.zip itself when the disposition header is hidden", async () => {
    const { client } = clientReturning(
      () => new Response(new Uint8Array([0x50, 0x4b]), { status: 200, headers: { "content-type": "application/zip" } }),
    );
    const out = await client.models3d.convert(GLB, { from: "glb", to: "obj", package: "zip" });
    expect(out.filename).toBe("model.obj.zip");
  });

  it("accepts an ArrayBuffer or a Blob as well as a typed array", async () => {
    const { client, seen } = clientReturning(() => objResponse());
    const blob = new Blob([GLB]);
    await client.models3d.convert(GLB.buffer, { from: "glb", to: "obj" });
    await client.models3d.convert(blob, { from: "glb", to: "obj" });
    expect(seen[0]!.body).toBe(GLB.buffer);
    expect(seen[1]!.body).toBe(blob);
  });

  it("rejects with the error the server names, param included", async () => {
    const { client } = clientReturning(() =>
      new Response(
        JSON.stringify({
          error: {
            code: "format_unsupported",
            message: "`to` 'fbx' cannot be converted; supported: glb, obj, stl, ply",
            param: "to",
            type: "validation_error",
          },
        }),
        { status: 400, headers: { "content-type": "application/json" } },
      ),
    );
    const err = await client.models3d.convert(GLB, { from: "glb", to: "fbx" }).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(LiteGenAPIError);
    expect(err).toMatchObject({ status: 400, code: "format_unsupported", param: "to" });
  });
});

describe("models3d.convertFormats", () => {
  it("reads the converter's containers and input cap", async () => {
    const { client, seen } = clientReturning(() =>
      new Response(JSON.stringify({ formats: ["glb", "obj", "stl", "ply"], max_input_bytes: 134217728 }), {
        status: 200,
        headers: { "content-type": "application/json" },
      }),
    );
    const caps = await client.models3d.convertFormats();
    expect(seen[0]!.url).toBe("https://litegen.test/v1/utils/models3d/formats");
    expect(seen[0]!.method).toBe("GET");
    expect(caps.formats).toEqual(["glb", "obj", "stl", "ply"]);
    expect(caps.max_input_bytes).toBe(134217728);
  });
});

describe("models3d.convert timeout", () => {
  /** A fetch that answers after `ms`, or rejects the way fetch does when its signal aborts. */
  function slowFetch(ms: number) {
    return vi.fn(
      (_url: string, init?: RequestInit) =>
        new Promise<Response>((resolve, reject) => {
          const t = setTimeout(() => resolve(objResponse()), ms);
          init?.signal?.addEventListener("abort", () => {
            clearTimeout(t);
            reject(new DOMException("The operation was aborted.", "AbortError"));
          });
        }),
    );
  }

  // The client-wide timer covers the upload and the conversion, which a
  // large file outlives; the call can say how long it needs.
  it("takes a per-call timeout in place of the client-wide one", async () => {
    const client = new LiteGenClient({
      baseUrl: "https://litegen.test",
      apiKey: "sk_test",
      timeoutMs: 30,
      fetch: slowFetch(120) as unknown as typeof fetch,
    });
    await expect(client.models3d.convert(GLB, { from: "glb", to: "obj" })).rejects.toMatchObject({
      name: "LiteGenTimeoutError",
    });
    const out = await client.models3d.convert(GLB, { from: "glb", to: "obj", timeoutMs: 2000 });
    expect(out.format).toBe("obj");
  });
});
