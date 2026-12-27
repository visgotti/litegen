#!/usr/bin/env node
// Smoke-test a LiteGen MCP endpoint with the official MCP TypeScript SDK.
//
//   LITEGEN_MCP_URL   endpoint (default http://127.0.0.1:4000/mcp)
//   LITEGEN_API_KEY   sent as "Authorization: Bearer <key>" when set
//
//   node smoke.mjs                     connect, list tools, call list_models
//   node smoke.mjs --generate <model>  also call generate_image with <model>
//   node smoke.mjs --edit <model> <image file>
//                                      also send the file with create_upload and
//                                      call generate_image with it as the reference
//
// Exits 0 when every step succeeds, 1 on any failure.

import { readFile } from "node:fs/promises";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";

const DEFAULT_URL = "http://127.0.0.1:4000/mcp";
const PROMPT = "A red lighthouse on a cliff at dusk";
const GENERATE_TIMEOUT_MS = 600_000;
const USAGE = "usage: node smoke.mjs [--generate <image model id>] [--edit <image model id> <image file>]";

function parseArgs(argv) {
  const args = { generate: null, edit: null };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--generate") {
      args.generate = argv[++i];
      if (!args.generate || args.generate.startsWith("--")) throw new Error(`--generate needs a model id\n${USAGE}`);
    } else if (arg === "--edit") {
      const [model, file] = [argv[++i], argv[++i]];
      if (!model || !file || model.startsWith("--") || file.startsWith("--")) throw new Error(`--edit needs a model id and an image file\n${USAGE}`);
      args.edit = { model, file };
    } else if (arg === "--help" || arg === "-h") {
      console.log(USAGE);
      process.exit(0);
    } else {
      throw new Error(`unknown argument '${arg}'\n${USAGE}`);
    }
  }
  return args;
}

function textOf(result) {
  return (result.content ?? [])
    .filter((block) => block.type === "text")
    .map((block) => block.text)
    .join("\n");
}

async function call(client, name, args, options) {
  const result = await client.callTool({ name, arguments: args }, undefined, options);
  if (result.isError) throw new Error(`${name} returned a tool error: ${textOf(result)}`);
  return result;
}

// Calls generate_image and prints what it made.
async function generate(client, input) {
  // Some image models take minutes; the SDK's default request timeout is 60 s,
  // and the tool hands back a job's id after 45 unless it is told to wait longer.
  const generated = await call(client, "generate_image", { ...input, timeout_seconds: GENERATE_TIMEOUT_MS / 1000 }, { timeout: GENERATE_TIMEOUT_MS });
  // Images come back as URLs, or inline as b64_json when the server stores them inline.
  const images = generated.structuredContent?.data ?? [];
  const previews = generated.content.filter((block) => block.type === "image").length;
  if (images.length === 0) throw new Error(`generate_image returned no images: ${textOf(generated).slice(0, 300)}`);
  console.log(`generated  ${images.length} image(s) with ${input.model}, ${previews} preview(s)`);
  for (const { url: imageUrl } of images) {
    if (imageUrl) console.log(`           ${imageUrl.length > 120 ? `${imageUrl.slice(0, 117)}...` : imageUrl}`);
  }
}

// Sends a file from this machine through a one-use link, as an agent with a
// shell does with curl, and answers with the reference to pass.
async function upload(client, file) {
  const link = (await call(client, "create_upload", {})).structuredContent;
  const sent = await fetch(link.upload_url, { method: "PUT", body: await readFile(file) });
  const answer = await sent.json().catch(() => ({}));
  if (!sent.ok) throw new Error(`the upload was refused (${sent.status}): ${answer.error?.message ?? ""}`);
  console.log(`uploaded   ${file}: ${answer.kind}, ${answer.width}x${answer.height}, kept until ${answer.expires_at}`);
  return answer.reference;
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const url = process.env.LITEGEN_MCP_URL || DEFAULT_URL;
  const key = process.env.LITEGEN_API_KEY;
  const headers = key ? { Authorization: `Bearer ${key}` } : {};

  const transport = new StreamableHTTPClientTransport(new URL(url), { requestInit: { headers } });
  const client = new Client({ name: "litegen-mcp-smoke", version: "1.0.0" });
  await client.connect(transport);

  try {
    const server = client.getServerVersion();
    console.log(`connected  ${url} (${server?.name ?? "unknown"} ${server?.version ?? ""})`.trimEnd());

    const { tools } = await client.listTools();
    console.log(`tools      ${tools.length}`);
    if (tools.length === 0) throw new Error("the endpoint lists no tools for this credential");

    const names = new Set(tools.map((tool) => tool.name));
    if (names.has("list_models")) {
      const listed = await call(client, "list_models", { media_type: "image" });
      const models = listed.structuredContent?.data;
      if (!Array.isArray(models)) throw new Error(`list_models returned no data array: ${textOf(listed).slice(0, 300)}`);
      console.log(`models     ${models.length} image models${models.length ? `, e.g. ${models[0].id}` : ""}`);
    } else if (names.has("get_my_limits")) {
      // A key that manages alone, or ?toolsets= without the catalog.
      await call(client, "get_my_limits", {});
      console.log("limits     get_my_limits ok");
    } else {
      throw new Error("the endpoint lists neither list_models nor get_my_limits");
    }

    if ((args.generate || args.edit) && !names.has("generate_image")) {
      throw new Error("--generate and --edit need generate_image, which this endpoint does not list for this key");
    }
    if (args.generate) await generate(client, { model: args.generate, prompt: PROMPT });
    if (args.edit) {
      await generate(client, { model: args.edit.model, prompt: PROMPT, reference_images: [await upload(client, args.edit.file)] });
    }
  } finally {
    await client.close();
  }
  console.log("ok");
}

main().catch((err) => {
  console.error(`smoke failed: ${err?.message ?? err}`);
  process.exit(1);
});
