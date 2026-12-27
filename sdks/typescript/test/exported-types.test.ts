import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { expect, it } from "vitest";

const read = (rel: string) => readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");

it("every type a method takes or answers can be imported by its name", () => {
  const client = read("../src/client.ts");
  const index = read("../src/index.ts");
  const nowhere = [...client.matchAll(/^type (\w+) = Schemas\["(\w+)"\];/gm)]
    .filter(([, alias]) => new RegExp(`^  (?:async )?\\w+\\(.*\\b${alias}\\b|\\): Promise<.*\\b${alias}\\b`, "m").test(client))
    .map(([, , schema]) => schema!)
    .filter((schema) => !new RegExp(`\\b${schema}\\b`).test(index));
  expect(nowhere).toEqual([]);
});
