// Runway names each size a model makes ("1920:1088"); litegen's callers name a
// shape and a tier. The tables between the two stand in the Runway adapters.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

import { SOURCES, adapterTables, check, tableFor } from '../runway-sizes.mjs';

const snapshot = readFileSync(fileURLToPath(new URL('../snapshots/runway/openapi.txt', import.meta.url)), 'utf8');

test('the adapters turn every shape and tier into a size that Runway takes, and leave none of its out', () => {
  const adapters = SOURCES.map(({ endpoints, file }) => ({ endpoints, tables: adapterTables(readFileSync(file, 'utf8')) }));
  assert.ok(adapters.every(({ tables }) => tables.size > 20), 'both adapters list what they resell');
  assert.deepEqual(check(snapshot, adapters), []);
});

/** A snapshot whose one endpoint takes these `ratio` values for each model. */
const spec = (models, gone = '') =>
  `# deprecated values\n${gone}\n\n${JSON.stringify({
    'POST /v1/text_to_image (application/json)': {
      oneOf: Object.entries(models).map(([model, ratios]) => ({ properties: { model: { const: model }, ratio: { anyOf: [{ enum: ratios }, { const: 'auto' }] } } })),
    },
  }, null, 2)}\n`;

const RUST = `
/// one, two: the same sizes.
const ONE_SIZES: &[Size] = &[
    ("1:1", "1K", "1024:1024"), ("16:9", "1K", "1344:768"),
    ("1:1", "2K", "2048:2048"), ("16:9", "2K", "2752:1536"),
];
const RESOLD: &[Resold] = &[
    Resold { wire: "one", sizes: ONE_SIZES, tags: true, ..PLAIN },
    Resold { wire: "two", sizes: ONE_SIZES, sizes_with_refs: TWO_SIZES, ..PLAIN },
    Resold { wire: "shapeless", ..PLAIN },
];
const TWO_SIZES: &[Size] = &[
    ("9:16", "1K", "768:1344"),
];
`;
const adapters = [{ endpoints: ['/v1/text_to_image'], tables: adapterTables(RUST) }];
const ONE = ['1024:1024', '1344:768', '2048:2048', '2752:1536'];

test('a size that went, and a shape or a tier that came, are named with their model', () => {
  assert.deepEqual(check(spec({ one: ONE, two: [...ONE, '768:1344'], shapeless: ['auto'] }), adapters), []);
  const said = check(spec({ one: ['1024:1024', '1344:768', '2048:2048', '768:1344', '4096:4096'], two: [...ONE, '768:1344'] }), adapters);
  assert.deepEqual(said, [
    'one: Runway takes no 2752:1536 any more (16:9 at 2K)',
    'one: Runway takes 768:1344, and the table has no 9:16 at 1K',
    'one: Runway takes 4096:4096, and the table has no 1:1 at 4K',
  ]);
  // A second size of a shape and tier it has is no gap, nor is one Runway asks nobody to send.
  assert.deepEqual(check(spec({ one: [...ONE, '1360:752', '768:1344'], two: [...ONE, '768:1344'] }, '/v1/text_to_image one ratio 768:1344: Use "1080:1920" instead.'), adapters), []);
  assert.deepEqual(check(spec({ two: [...ONE, '768:1344'] }), adapters), ['one: Runway lists no sizes for it any more']);
  assert.deepEqual(check(spec({ one: ONE, two: [...ONE, '768:1344'], shapeless: ['1024:1024'] }), adapters), ['shapeless: Runway takes 1024:1024, and the table has no 1:1 at 1K']);
});

test('a row is read however it is laid out, and a file without one is no good news', () => {
  // As the formatter writes them.
  const laidOut = RUST
    .replace('Resold { wire: "one", sizes: ONE_SIZES, tags: true, ..PLAIN },', 'Resold {\n        wire: "one",\n        sizes: ONE_SIZES,\n        tags: true,\n        ..PLAIN\n    },')
    .replace('("1:1", "1K", "1024:1024"), ("16:9", "1K", "1344:768"),', '("1:1", "1K", "1024:1024"),\n    ("16:9", "1K", "1344:768"),')
    .replace('const TWO_SIZES: &[Size] = &[', 'const TWO_SIZES: &[Size] =\n    &[');
  assert.deepEqual(adapterTables(laidOut), adapterTables(RUST));
  assert.throws(() => adapterTables(RUST.replace('const TWO_SIZES', 'const OTHER_SIZES')), /TWO_SIZES/);
  // A row that is commented out is none, and braces within a row don't end it.
  const row = 'Resold { wire: "one", sizes: ONE_SIZES, tags: true, ..PLAIN },';
  const more = RUST.replace(row, `// Resold { wire: "gone", sizes: GONE_SIZES, ..PLAIN },\n    ${row.replace('sizes:', 'auto: Some(Auto { up: 1 }), sizes:')}`);
  assert.notEqual(more, RUST);
  assert.deepEqual(adapterTables(more), adapterTables(RUST));
  assert.throws(() => adapterTables('const RESOLD: &[Other] = &[];\n'), /no resold model/);
});

test("a new model's table is written to paste, one line a tier", () => {
  assert.equal(
    tableFor(spec({ new_model: ['2048:2048', '1344:768', '1024:1024', '2752:1536'] }), 'new_model'),
    '/// new_model.\nconst NEW_MODEL_SIZES: &[Size] = &[\n'
      + '    ("1:1", "1K", "1024:1024"), ("16:9", "1K", "1344:768"),\n'
      + '    ("1:1", "2K", "2048:2048"), ("16:9", "2K", "2752:1536"),\n];\n',
  );
  assert.throws(() => tableFor(spec({ one: ONE }), 'nobody'), /lists no sizes for nobody/);
});
