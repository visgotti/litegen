/**
 * The commands and programs the site shows to be copied (src/config/samples.ts):
 * the models they name can be used, and stay so, and what they install and
 * start is what this repository has.
 */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { readCatalog } from './catalog.mjs';
import * as samples from '../src/config/samples.ts';

const REPO = join(dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const read = (path) => readFileSync(join(REPO, path), 'utf8');
const catalog = new Map(readCatalog().map((row) => [row.id, row]));

test('each model a sample names is in the catalog, and its vendor has no plan to end it', () => {
  const named = Object.entries(samples).flatMap(([name, text]) => [...text.matchAll(/\b([a-z0-9]+\/[a-z0-9][\w.:-]*)/g)]
    .map(([, id]) => [name, id]).filter(([, id]) => read('models/mock.yaml').includes(`provider: ${id.split('/')[0]}\n`) || [...catalog.keys()].some((k) => k.startsWith(`${id.split('/')[0]}/`))));
  assert.ok(named.length >= 6, JSON.stringify(named));
  for (const [name, id] of named) {
    if (id.startsWith('mock/')) {
      assert.match(read('models/mock.yaml'), new RegExp(`- id: ${id}\\n`), name);
      continue;
    }
    const row = catalog.get(id);
    assert.ok(row, `${name}: ${id} isn't in the catalog`);
    assert.deepEqual([row.deprecated_at, row.retires_at], [undefined, undefined], `${name}: ${id} is on its way out, for ${row.replaced_by}`);
  }
});

test('the SDKs are installed from where they are, under the names they have', () => {
  const python = /^name = "(.*)"$/m.exec(read('sdks/python/pyproject.toml'))[1];
  assert.match(samples.SDK_PY_INSTALL, new RegExp(`"${python} @ git\\+https://github\\.com/visgotti/litegen#subdirectory=sdks/python"`));
  const { name, version, scripts } = JSON.parse(read('sdks/typescript/package.json'));
  assert.ok(scripts.build);
  // Packed, and the packed file installed: of a folder npm installs what it is built with too, a hundred packages.
  assert.match(samples.SDK_TS_INSTALL, /^\(cd litegen\/sdks\/typescript && npm ci && npm run build && npm pack\)$/m);
  const packed = `${name.replace('@', '').replace('/', '-')}-${version}.tgz`;
  assert.equal(samples.SDK_TS_INSTALL.split('\n').at(-1), `npm install ./litegen/sdks/typescript/${packed}`);
  assert.ok(samples.SDK_TS_CODE.includes(`from '${name}'`));
  assert.ok(read('sdks/typescript/README.md').includes(samples.SDK_TS_INSTALL), "the package's README says the same");
});

test('the quickstart starts what the repository has, under keys of its own, and calls it with the one it made', () => {
  // The README's lines, so that whoever mends one of the two mends both.
  for (const shown of [samples.QUICKSTART_RUN, samples.QUICKSTART_CALL]) assert.ok(read('README.md').includes(shown), `README.md has it otherwise:\n${shown}`);
  // Whoever copied a key off this page had a gateway that everybody who reads the page could use.
  assert.doesNotMatch(`${samples.QUICKSTART_RUN}\n${samples.QUICKSTART_CALL}`, /KEY=[\w-]|Bearer [\w-]/);

  const [clone, ...rest] = samples.QUICKSTART_RUN.split('\n');
  assert.match(clone, /^git clone https:\/\/github\.com\/visgotti\/litegen\.git && cd litegen$/);
  assert.equal(rest.pop(), 'docker compose up -d');
  assert.match(read('docker-compose.yml'), /path: \.env\b/);
  /** What the commands between the two leave behind, run in a folder of their own. */
  const made = () => {
    const folder = mkdtempSync(join(tmpdir(), 'quickstart-'));
    try {
      writeFileSync(join(folder, '.env.example'), read('.env.example'));
      execFileSync('bash', ['-ec', rest.join('\n')], { cwd: folder });
      const setTo = Object.fromEntries([...readFileSync(join(folder, '.env'), 'utf8').matchAll(/^([A-Z]\w*)=(.*)$/gm)].map(([, name, value]) => [name, value]));
      const [takesTheKey, ...call] = samples.QUICKSTART_CALL.split('\n');
      const sent = execFileSync('bash', ['-ec', `${takesTheKey}\nprintf %s "$LITEGEN_API_KEY"`], { cwd: folder, encoding: 'utf8' });
      return { setTo, sent, call: call.join('\n'), mode: statSync(join(folder, '.env')).mode & 0o777 };
    } finally {
      rmSync(folder, { recursive: true });
    }
  };
  const [first, second] = [made(), made()];
  assert.match(first.setTo.LITEGEN__MASTER_KEY, /^[0-9a-f]{64}$/);
  assert.equal(Buffer.from(first.setTo.LITEGEN__SECRETS_KEY, 'base64').length, 32);
  assert.notEqual(first.setTo.LITEGEN__MASTER_KEY, second.setTo.LITEGEN__MASTER_KEY);
  assert.equal(first.mode, 0o600, 'nobody else on the computer reads it');
  assert.equal(first.sent, first.setTo.LITEGEN__MASTER_KEY);
  // The call works on what was started: for a model that needs no vendor's key, which that file turns on.
  assert.equal(first.setTo.LITEGEN__PROVIDERS__MOCK__API_KEY, '');
  const { model } = JSON.parse(/-d '(.*?)'/s.exec(first.call)[1]);
  assert.equal(model, samples.TEST_MODEL);
  assert.match(first.call, /http:\/\/localhost:4000\/v1\/images\/generations/);
});

test("no command in the documents sends the reader's key to somebody else's server", () => {
  // Whoever runs a server of their own copies a command with that server's key in the environment. The hosted service is named beside it.
  const pages = ['README.md', 'sdks/README.md', 'sdks/typescript/README.md', 'sdks/python/README.md',
    ...readdirSync(join(REPO, 'docs'), { recursive: true }).filter((f) => f.endsWith('.md') && !f.startsWith('superpowers')).map((f) => `docs/${f}`)];
  assert.ok(pages.length > 30, `${pages.length} pages`);
  const blocks = pages.flatMap((page) => [...read(page).matchAll(/^[ \t]*```[\s\S]*?^[ \t]*```/gm)].map(([block]) => [page, block]));
  assert.ok(blocks.length > 200, `${blocks.length} blocks`);
  assert.deepEqual(blocks.filter(([, block]) => /app\.litegen\.ai/.test(block)).map(([page, block]) => `${page}: ${block.slice(0, 120)}`), []);
  const texts = Object.entries(JSON.parse(read('sdks/openapi.json')).paths).flatMap(([path, item]) => Object.values(item).map((op) => [path, `${op.summary}\n${op.description}`]));
  assert.deepEqual(texts.filter(([, text]) => /curl[^`]*app\.litegen\.ai/.test(text)).map(([path]) => path), []);
});
