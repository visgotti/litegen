#!/usr/bin/env node
// check.mjs: what CI would say of the tree as it is, before you push.
//
//   npm run check              the Node parts: lint, types, unit tests and builds, side by side
//   npm run check -- --rust    and then the server's: clippy and its tests, in litegen-core/target
//
// The commands are ci.yml's own, by scripts/ci/run-job.mjs. What takes a browser or a built server is left to
// `npm run ci -- <job>`.
import { spawn } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const RUN = fileURLToPath(new URL('run-job.mjs', import.meta.url));
const NODE_JOBS = [['scripts'], ['sdk-typescript'], ['viewer'], ['landing'], ['dashboard', '--until', 'Chromium']];
const RUST = ['core', '--here', '--steps', 'Clippy,Tests (lib,The timing tests'];

const args = process.argv.slice(2);
const rust = args.includes('--rust');
const more = args.filter((arg) => arg !== '--rust');
const logs = join(tmpdir(), 'litegen-ci');
mkdirSync(logs, { recursive: true });

function run([job, ...how]) {
  const began = Date.now();
  return new Promise((resolve) => {
    let said = '';
    const child = spawn(process.execPath, [RUN, job, ...how, ...more], { stdio: ['ignore', 'pipe', 'pipe'] });
    for (const stream of [child.stdout, child.stderr]) stream.on('data', (chunk) => { said += chunk; });
    child.on('close', (code) => {
      const log = join(logs, `check-${job}.log`);
      writeFileSync(log, said);
      const took = `${((Date.now() - began) / 1000).toFixed(0)} s`;
      if (code === 0) console.log(`ok      ${job}  (${took})`);
      else console.log(`FAILED  ${job}  (${took})\n${said.trimEnd().split('\n').slice(-45).map((line) => `  ${line}`).join('\n')}\n  (all of it: ${log})`);
      resolve(code === 0);
    });
  });
}

console.log(`Running ${NODE_JOBS.map(([job]) => job).join(', ')}, on clean copies. This takes a few minutes.`);
const results = await Promise.all(NODE_JOBS.map(run));
if (rust) {
  console.log('Running clippy and the tests of the server. The first time this takes long.');
  results.push(await run(RUST));
}
console.log(results.every(Boolean) ? 'All passed.' : 'Not all passed.');
process.exit(results.every(Boolean) ? 0 : 1);
