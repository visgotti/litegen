/**
 * The commands and programs the site shows to be copied (src/config/samples.ts):
 * the models they name can be used, and stay so, and what they install and
 * start is what this repository has.
 */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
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
  const { name, scripts } = JSON.parse(read('sdks/typescript/package.json'));
  assert.ok(scripts.build);
  assert.match(samples.SDK_TS_INSTALL, /cd litegen\/sdks\/typescript && npm ci && npm run build/);
  assert.match(samples.SDK_TS_INSTALL, /npm install \.\/litegen\/sdks\/typescript$/m);
  assert.ok(samples.SDK_TS_CODE.includes(`from '${name}'`));
});

test('the quickstart starts what the repository has, and calls it with the key it was started with', () => {
  const compose = read('docker-compose.yml');
  for (const setting of [...samples.QUICKSTART_RUN.matchAll(/^([A-Z][A-Z0-9_]+)=/gm)].map(([, name]) => name)) {
    // By a name litegen reads: its own, or a vendor's.
    assert.ok(read('.env.example').includes(`${setting}=`), `${setting} isn't in .env.example`);
  }
  assert.match(compose, /path: \.env\b/);
  const key = /^LITEGEN__MASTER_KEY=(\S+)$/m.exec(samples.QUICKSTART_RUN)[1];
  assert.ok(samples.QUICKSTART_CALL.includes(`Authorization: Bearer ${key}`));
  assert.match(samples.QUICKSTART_CALL, /http:\/\/localhost:4000\/v1\/images\/generations/);
});
