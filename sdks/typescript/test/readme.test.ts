import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { expect, it } from "vitest";

const PACKAGE = dirname(dirname(fileURLToPath(import.meta.url)));
const PAGES = ["README.md", "../../docs/async-images.md"];

/** What a reader has at hand when they come to a piece in the middle of a page. */
const AT_HAND = `
declare const litegen: LiteGenClient, client: LiteGenClient;
declare const image: import("@litegen/sdk").ImageGenerationResponse;
declare const express: any;
declare const app: { post(path: string, body: unknown, handler: (req: any, res: any, next: any) => unknown): void };
`;

/** Every TypeScript piece of the pages as one program: their imports together, then each piece in a function of its own. */
function program(): string {
  const imports = new Map([["@litegen/sdk", new Set(["LiteGenClient"])]]);
  const pieces: string[] = [];
  for (const page of PAGES) {
    for (const [, code] of readFileSync(join(PACKAGE, page), "utf8").matchAll(/^```ts\n(.*?)^```/gms)) {
      const body = code!.replace(/^import \{(.*)\} from ['"](.*)['"];\n/gm, (_line, names: string, from: string) => {
        const named = imports.get(from) ?? new Set();
        for (const name of names.split(",")) named.add(name.trim());
        imports.set(from, named);
        return "";
      });
      pieces.push(`async function piece${pieces.length}() {\n${body}}`);
    }
  }
  expect(pieces.length).toBeGreaterThanOrEqual(10);
  return [...[...imports].map(([from, names]) => `import { ${[...names].join(", ")} } from "${from}";`), AT_HAND, ...pieces].join("\n");
}

it("every example of the pages is a program that compiles, strictly", () => {
  const { config } = ts.readConfigFile(join(PACKAGE, "tsconfig.json"), ts.sys.readFile);
  const { options } = ts.parseJsonConfigFileContent(config, ts.sys, PACKAGE);
  options.paths = { "@litegen/sdk": [join(PACKAGE, "src/index.ts")] };
  const name = join(PACKAGE, "test", "readme-examples.ts"); // never written: the compiler asks for it, and gets this
  const examples = ts.createSourceFile(name, program(), ts.ScriptTarget.ES2022);
  const host = ts.createCompilerHost(options);
  const { getSourceFile, fileExists } = host;
  host.getSourceFile = (file, ...how) => (file === name ? examples : getSourceFile(file, ...how));
  host.fileExists = (file) => file === name || fileExists(file);
  const said = ts.getPreEmitDiagnostics(ts.createProgram([name], options, host)).map(({ file, start = 0, messageText }) => {
    const line = file?.text.slice(0, start).split("\n").length ?? 0;
    return `${file?.text.split("\n")[line - 1]?.trim()}: ${ts.flattenDiagnosticMessageText(messageText, " ")}`;
  });
  expect(said).toEqual([]);
}, 60_000);
