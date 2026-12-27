#!/usr/bin/env node
// The rows of models/*.yaml whose vendor has stopped serving them.
//
// The server acts by itself: from the day after a row's `retires_at` it neither
// lists nor serves the model, and names its successor. What is left is to take
// the row out, with what hangs on it. No test of the code asks for that, since
// it would turn every branch red on a vendor's date, whoever pushed what. This
// does, each morning (.github/workflows/audit.yml) and in the weekly drift run
// (pipeline.mjs).
//
//   node scripts/model-drift/retired.mjs
//
// Exit: 0 none · 1 rows to remove · 2 a bad command line.
import { join, dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { loadLifecycle, pastShutdown, saysGone } from './lib.mjs';

if (process.argv.length > 2) {
  process.stderr.write('usage: node scripts/model-drift/retired.mjs\n');
  process.exit(2);
}
const modelsDir = process.env.LITEGEN_MODELS_DIR ?? join(resolve(dirname(fileURLToPath(import.meta.url)), '..', '..'), 'models');
const gone = pastShutdown(modelsDir);
if (gone.length) {
  process.stdout.write(
    `Take these rows out of models/*.yaml, by section C of .claude/skills/provider-standards/references/touchpoints.md:\n${gone.map((m) => `  ${saysGone(m)}\n`).join('')}`,
  );
  process.exitCode = 1;
} else {
  const next = [...loadLifecycle(modelsDir)].filter(([, m]) => m.retires_at).sort(([, a], [, b]) => a.retires_at.localeCompare(b.retires_at))[0];
  process.stdout.write(`No row is past its vendor's shutdown date.${next ? ` Next: ${next[0]} on ${next[1].retires_at}.` : ''}\n`);
}
