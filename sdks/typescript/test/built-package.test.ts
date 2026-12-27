import { execFile } from "node:child_process";
import { copyFile, mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { afterAll, beforeAll, describe, expect, it } from "vitest";

const run = promisify(execFile);
const here = (rel: string) => fileURLToPath(new URL(rel, import.meta.url));

/** The package as `npm run build` makes it, but for its types. Built for this run: `dist/` may be older than the source. */
let built: string;

beforeAll(async () => {
  built = await mkdtemp(join(tmpdir(), "litegen-sdk-"));
  await copyFile(here("../package.json"), join(built, "package.json"));
  const tsup = here("../node_modules/tsup/dist/cli-default.js");
  await run(process.execPath, [tsup, "--no-dts", "--out-dir", join(built, "dist")], { cwd: here("..") });
}, 60_000);

afterAll(() => rm(built, { recursive: true, force: true }));

describe("the built package", () => {
  // Node loads its fetch, and the dispatcher that holds the limits, on first use, so only a new process shows this.
  it.each([
    ["import", "module", 'import { LiteGenClient } from "@litegen/sdk";'],
    ["require", "commonjs", 'const { LiteGenClient } = require("@litegen/sdk");'],
  ])("lifts the limits of Node's own fetch for a program's first request too (%s)", async (_how, type, load) => {
    const program = `${load}
      globalThis.fetch = async (_url, init) => {
        console.log(typeof init.dispatcher?.dispatch);
        return Response.json({});
      };
      new LiteGenClient().health.live();`;
    const { stdout } = await run(process.execPath, [`--input-type=${type}`, "--eval", program], { cwd: built });
    expect(stdout.trim()).toBe("function");
  });
});
