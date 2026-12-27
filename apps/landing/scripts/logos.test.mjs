/** The logos are small files for a small place: a tile of 28 px (38 in the diagram), and 34 px in the bar. */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';

const at = (path) => new URL(`../${path}`, import.meta.url);
const files = readdirSync(at('public/logos'));
const bytes = (file) => readFileSync(at(`public/logos/${file}`));

/** Width over height, from a PNG's head or an SVG's viewBox. */
function shape(file) {
  const data = bytes(file);
  if (file.endsWith('.png')) return data.readUInt32BE(16) / data.readUInt32BE(20);
  const [, , width, height] = /viewBox="([^"]+)"/.exec(data.toString())[1].split(/[\s,]+/).map(Number);
  return width / height;
}

test('a logo weighs little: a phone downloads every one of them with the home page', () => {
  assert.deepEqual(files.filter((f) => bytes(f).length > 20_000).map((f) => `${f}: ${bytes(f).length} bytes`), []);
});

test('a logo is a mark, not a word: at 28 px nobody reads a word', () => {
  assert.deepEqual(files.map((f) => [f, shape(f)]).filter(([, ratio]) => ratio > 1.4 || ratio < 0.7), []);
});

test('every logo is somebody\'s, and nobody\'s is missing', () => {
  const vendors = JSON.parse(readFileSync(at('src/config/providers.json'), 'utf8')).flatMap((p) => p.logo ?? []);
  assert.deepEqual([...files].sort(), [...vendors, 'litegen-logo.png'].sort());
  const nodes = readFileSync(at('src/components/infra-flow/nodes.ts'), 'utf8');
  assert.deepEqual([...nodes.matchAll(/logo: '([^']+)'/g)].map(([, f]) => f).sort(), [...vendors].sort());
});
