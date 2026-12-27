// `.superpowers/` is where a run writes its notes, and git ignores it: what
// stands there is on one computer, until somebody clears it.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const REPO = fileURLToPath(new URL('../../../', import.meta.url));
/** The drift run's own output goes there, and these say so. */
const OUTPUT = ['scripts/model-drift/README.md', 'scripts/model-drift/pipeline.mjs', 'scripts/model-drift/test/pipeline.test.mjs', 'scripts/model-drift/test/cited-files.test.mjs'];

test('no file of the server or of the scripts sends its reader to a file git ignores', () => {
  const read = (folder) =>
    readdirSync(folder, { withFileTypes: true }).flatMap((entry) => {
      const path = join(folder, entry.name);
      if (entry.isDirectory()) return ['node_modules', 'target', 'snapshots', '.git'].includes(entry.name) ? [] : read(path);
      return /\.(rs|mjs|js|ts|py|md|yaml|yml|toml|sh|json)$/.test(entry.name) ? [path] : [];
    });
  const citing = ['litegen-core', 'models', 'scripts'].flatMap((folder) => read(join(REPO, folder))).flatMap((path) => {
    const name = relative(REPO, path);
    if (OUTPUT.includes(name)) return [];
    return readFileSync(path, 'utf8').split('\n').flatMap((line, i) => (line.includes('.superpowers/') ? [`${name}:${i + 1}`] : []));
  });
  assert.deepEqual(citing, []);
});
