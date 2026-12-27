// A `test.only` left in a browser suite would make CI run that one test and
// pass: Playwright refuses one only when its config says so.
import assert from 'node:assert/strict';
import { globSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const root = fileURLToPath(new URL('../..', import.meta.url));
const configs = globSync(['dashboard/playwright*.config.ts', 'apps/*/playwright*.config.ts'], { cwd: root });

test('every Playwright config refuses a test.only in CI', () => {
  assert.ok(configs.length >= 7, `found only ${configs}`);
  const without = configs.filter((file) => !readFileSync(`${root}/${file}`, 'utf8').includes('forbidOnly: !!process.env.CI,'));
  assert.deepEqual(without, []);
});
