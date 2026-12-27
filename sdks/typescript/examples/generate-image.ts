import { writeFile } from "node:fs/promises";
import { LiteGenClient } from "../src";

const client = new LiteGenClient({
  baseUrl: process.env.LITEGEN_BASE_URL ?? "http://localhost:4000",
  apiKey: process.env.LITEGEN_API_KEY,
});

const result = await client.images.generate({
  prompt: "a serene mountain landscape at sunset, oil painting",
  model: "openai/gpt-image-2.6-flare",
  size: "1024x1024",
  quality: "high",
});

console.log("Image URL:", result.data[0]?.url);
console.log("Provider:", result.provider);
if (result.usage) {
  console.log("Cost USD:", result.usage.cost_usd);
}

// The file itself. The key is enough, also where its link is private.
const file = await client.generations.downloadAsset(result.id, 0);
await writeFile("landscape.png", Buffer.from(await file.arrayBuffer()));
