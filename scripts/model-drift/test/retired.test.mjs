// A row past its `retires_at` is reported by the two things that run whatever
// anybody pushed, and by no test of the code: on a vendor's date nobody's
// change is wrong.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

import { pastShutdown } from '../lib.mjs';
import { runPipeline } from '../pipeline.mjs';

const row = (id, retires) => `  - id: ${id}\n    provider: acme\n    media_type: image\n${retires ? `    retires_at: "${retires}"\n` : ''}`;

/** A catalog of three acme models: one that goes on, one gone since New Year 2001, and one that goes on 2999-02-08. */
function catalog() {
  const dir = mkdtempSync(join(tmpdir(), 'drift-retired-'));
  writeFileSync(join(dir, 'acme.yaml'), `models:\n${row('acme/stays')}${row('acme/gone', '2000-12-31')}${row('acme/goes', '2999-02-08')}`);
  return dir;
}

test('a row is past its shutdown from the day after its retires_at: on the day itself the vendor still serves it', () => {
  const dir = catalog();
  assert.deepEqual(pastShutdown(dir, '2000-12-31'), []);
  assert.deepEqual(pastShutdown(dir, '2001-01-01'), [{ id: 'acme/gone', retires_at: '2000-12-31' }]);
  assert.deepEqual(pastShutdown(dir, '2999-02-09').map((m) => m.id), ['acme/gone', 'acme/goes']);
});

const SCRIPT = fileURLToPath(new URL('../retired.mjs', import.meta.url));
const retired = (dir, ...args) => spawnSync(process.execPath, [SCRIPT, ...args], { encoding: 'utf8', env: { ...process.env, LITEGEN_MODELS_DIR: dir } });

test('retired.mjs fails naming the row, its date and where the steps are, and says so when there is none', () => {
  const dir = catalog();
  const found = retired(dir);
  assert.equal(found.status, 1, found.stderr);
  assert.match(found.stdout, /acme\/gone: its vendor stopped serving it on 2000-12-31/);
  assert.match(found.stdout, /touchpoints\.md/);
  assert.doesNotMatch(found.stdout, /acme\/goes|acme\/stays/);
  writeFileSync(join(dir, 'acme.yaml'), `models:\n${row('acme/stays')}${row('acme/goes', '2999-02-08')}`);
  const none = retired(dir);
  assert.deepEqual([none.status, none.stdout], [0, 'No row is past its vendor\'s shutdown date. Next: acme/goes on 2999-02-08.\n']);
  assert.equal(retired(dir, '--dry-run').status, 2);
});

test('the weekly run names them as a step, and does not end clean', async () => {
  const modelsDir = catalog();
  const baselineDir = mkdtempSync(join(tmpdir(), 'drift-retired-base-'));
  const outDir = join(mkdtempSync(join(tmpdir(), 'drift-retired-out-')), 'run');
  const definitions = [{
    provider: 'acme',
    models: { 'acme/stays': 'stays-1', 'acme/gone': 'gone-1', 'acme/goes': 'goes-1' },
    sources: [{ key: 'docs', url: 'https://acme.test/llms.txt', expect: 'text', extract: /\b\w+-\d\b/g, snapshot: () => '' }],
    untyped: { 'acme/stays': 'fixture', 'acme/gone': 'fixture', 'acme/goes': 'fixture' },
    acknowledged: [],
  }];
  const fetchImpl = async () => ({ status: 200, contentType: 'text/plain', body: 'stays-1 gone-1 goes-1' });
  await runPipeline({ modelsDir, baselineDir, definitions, outDir, quotes: false, fetchImpl });
  const again = await runPipeline({ modelsDir, baselineDir: join(outDir, 'snapshots'), definitions, outDir: `${outDir}-2`, quotes: false, fetchImpl });
  assert.equal(again.exitCode, 1);
  assert.match(again.summary, /Remove the rows past their vendor's shutdown date \(touchpoints\.md, section C\):\n   acme\/gone: its vendor stopped serving it on 2000-12-31\n/);
  assert.equal(readFileSync(join(`${outDir}-2`, 'summary.txt'), 'utf8'), again.summary);
});

test('the Audit workflow runs it by itself each morning, and never as part of the checks of a push', () => {
  const audit = readFileSync(fileURLToPath(new URL('../../../.github/workflows/audit.yml', import.meta.url)), 'utf8');
  const job = audit.slice(audit.indexOf('\n  retired-rows:'));
  assert.match(audit, /\n {4}- cron: /);
  assert.match(job, /\n {4}if: github\.workflow == 'Audit'\n/);
  assert.match(job, /run: node scripts\/model-drift\/retired\.mjs\n/);
});
