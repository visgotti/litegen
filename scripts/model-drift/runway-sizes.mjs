#!/usr/bin/env node
// Runway's sizes against the tables the Runway adapters hold.
//
// Runway takes a size as one of a list of its own for each model it resells
// ("1920:1088"), where litegen's callers name a shape and a tier. The tables
// that turn one into the other stand in litegen-core/src/providers/{image,
// video}/runway.rs. This says where a table no longer holds what its model
// takes, by a snapshot of Runway's OpenAPI document, and writes a new model's.
// A test holds the tables to the reviewed snapshot.
//
//   node scripts/model-drift/runway-sizes.mjs                 # the reviewed snapshot
//   node scripts/model-drift/runway-sizes.mjs <openapi.txt>   # a drift run's own
//   node scripts/model-drift/runway-sizes.mjs [<openapi.txt>] --table <model>
//
// A size has the named shape within 4.5% of it (Google's 4:3 is 3% off, its
// 1:8 4%), and the tier of the table's sizes nearest to its pixels.
//
// Exit: 0 every table is right (or one was written) · 1 some aren't · 2 a file
// that can't be read, or a bad command line.
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const at = (path) => fileURLToPath(new URL(path, import.meta.url));
const REVIEWED = at('snapshots/runway/openapi.txt');

/** The adapters, and the endpoints whose sizes each holds. */
export const SOURCES = [
  { endpoints: ['/v1/text_to_image'], file: at('../../litegen-core/src/providers/image/runway.rs') },
  { endpoints: ['/v1/text_to_video', '/v1/image_to_video'], file: at('../../litegen-core/src/providers/video/runway.rs') },
];

/** Tiers and shapes litegen leaves out on purpose; each table's comment says why. */
const LEFT_OUT = { nano_banana_3: ['8K'], 'seedream5.5': ['4K'], happywan_prime: ['1.90:1'] };

const SHAPES = ['1:1', '2:3', '3:2', '3:4', '4:3', '4:5', '5:4', '9:16', '16:9', '21:9', '2:1', '1:2', '1:4', '4:1', '1:8', '8:1', '19.5:9', '9:19.5', '20:9', '9:20', '12:5', '5:12'];
/** What a tier is called where a table has none near it, by its megapixels: a still's, then a clip's. */
const TIERS = { image: { '0.5K': 0.26, '1K': 1.05, '2K': 4.19, '4K': 16.8, '8K': 67 }, video: { '360p': 0.23, '480p': 0.41, '720p': 0.92, '1080p': 2.07, '4k': 8.29 } };

const parts = (size) => size.split(':').map(Number);
const apart = (a, b) => Math.abs(Math.log(a / b));
const nearest = (items, distance) => items.map((item) => [distance(item), item]).sort(([a], [b]) => a - b)[0];
const pixels = (size) => parts(size).reduce((a, b) => a * b) / 1e6;

function shapeOf(size) {
  const [w, h] = parts(size);
  const [off, shape] = nearest(SHAPES, (name) => { const [a, b] = parts(name); return apart(w / h, a / b); });
  return off < 0.045 ? shape : `${(w / h).toFixed(2)}:1`;
}

function tierOf(size, cells, kind) {
  const mine = cells.length ? nearest(cells, ([, , known]) => apart(pixels(size), pixels(known))) : null;
  if (mine && mine[0] < 0.4) return mine[1][1];
  const [, name] = nearest(Object.keys(TIERS[kind]), (tier) => apart(pixels(size), TIERS[kind][tier]));
  return name;
}

/** `endpoint model` → its sizes, of the ones Runway still asks for. */
function sizesIn(snapshot) {
  const old = new Set([...snapshot.matchAll(/^(\/v1\/\S+ \S+) ratio (\S+): Use /gm)].map(([, model, size]) => `${model} ${size}`));
  const found = new Map();
  const values = (node) => (!node || typeof node !== 'object' ? [] : [...(node.enum ?? []), ...('const' in node ? [node.const] : []), ...['anyOf', 'oneOf', 'allOf'].flatMap((k) => (node[k] ?? []).flatMap(values))]);
  const walk = (node, path) => {
    if (!node || typeof node !== 'object') return;
    if (node.properties?.model && node.properties.ratio) {
      for (const model of values(node.properties.model)) {
        const sizes = values(node.properties.ratio).filter((v) => /^\d{3,}:\d{3,}$/.test(v) && !old.has(`${path} ${model} ${v}`));
        found.set(`${path} ${model}`, [...new Set([...(found.get(`${path} ${model}`) ?? []), ...sizes])]);
      }
    }
    for (const child of Object.values(node)) walk(child, path);
  };
  for (const [request, schema] of Object.entries(JSON.parse(snapshot.slice(snapshot.indexOf('\n{\n'))))) walk(schema, request.split(' ')[1]);
  return found;
}

/** Each resold model of an adapter's source, however that is laid out → the cells of its tables: shape, tier, size. */
export function adapterTables(source) {
  const rust = source.replace(/^\s*\/\/.*$/gm, '');
  const cells = (body) => [...body.matchAll(/\(\s*"([^"]*)",\s*"([^"]*)",\s*"([^"]*)",?\s*\)/g)].map((m) => m.slice(1, 4));
  const tables = new Map([...rust.matchAll(/^const (\w+): &\[Size\] =\s*&\[([\s\S]*?)\];/gm)].map(([, name, body]) => [name, cells(body)]));
  /** What follows `at` up to the brace that closes the one before it. */
  const upToItsEnd = (at) => {
    let end = at;
    for (let depth = 1; end < rust.length; end += 1) {
      if (rust[end] === '{') depth += 1;
      if (rust[end] === '}') depth -= 1;
      if (!depth) break;
    }
    return rust.slice(at, end);
  };
  const rows = [...rust.matchAll(/\bResold(?:Video)? \{\s*wire: "([^"]+)",/g)].map((row) => [row[1], upToItsEnd(row.index + row[0].length)]);
  // Tables that nobody reads would all be right.
  if (!rows.length) throw new Error('no resold model found: the adapter is written another way than this reads');
  const table = (name) => {
    if (!tables.has(name)) throw new Error(`no table ${name} found: the adapter is written another way than this reads`);
    return tables.get(name);
  };
  return new Map(rows.map(([model, fields]) => [model, [...fields.matchAll(/sizes(?:_with_refs)?: (\w+_SIZES)/g)].flatMap(([, name]) => table(name))]));
}

/** What the adapters' tables have that Runway doesn't take, and the other way round. */
export function check(snapshot, adapters) {
  const said = [];
  const spec = sizesIn(snapshot);
  for (const { endpoints, tables } of adapters) {
    const kind = endpoints.some((e) => e.includes('video')) ? 'video' : 'image';
    for (const [model, cells] of tables) {
      const lists = endpoints.map((endpoint) => spec.get(`${endpoint} ${model}`)).filter(Boolean);
      const sizes = [...new Set(lists.flat())];
      if (!sizes.length) {
        if (cells.length) said.push(`${model}: Runway lists no sizes for it any more`);
        continue;
      }
      for (const [shape, tier, size] of cells) {
        if (!sizes.includes(size)) said.push(`${model}: Runway takes no ${size} any more (${shape}${tier && ` at ${tier}`})`);
      }
      for (const size of sizes.filter((size) => !cells.some((cell) => cell[2] === size))) {
        const [shape, tier] = [shapeOf(size), tierOf(size, cells, kind)];
        if (cells.some((cell) => cell[0] === shape && cell[1] === tier) || LEFT_OUT[model]?.some((out) => [shape, tier].includes(out))) continue;
        said.push(`${model}: Runway takes ${size}, and the table has no ${shape}${tier && ` at ${tier}`}`);
      }
    }
  }
  return said;
}

/** The Rust table of a model that has none yet: its shapes in order, one line a tier. */
export function tableFor(snapshot, model) {
  const [request, sizes] = [...sizesIn(snapshot)].find(([key, sizes]) => key.endsWith(` ${model}`) && sizes.length) ?? [];
  if (!sizes) throw new Error(`Runway lists no sizes for ${model}`);
  const kind = request.includes('video') ? 'video' : 'image';
  const lines = Object.keys(TIERS[kind]).map((tier) => sizes.filter((size) => tierOf(size, [], kind) === tier).map((size) => [shapeOf(size), tier, size]));
  const order = ([shape]) => (SHAPES.includes(shape) ? SHAPES.indexOf(shape) : SHAPES.length);
  const rows = lines.filter((cells) => cells.length).map((cells) => `    ${cells.sort((a, b) => order(a) - order(b)).map((cell) => `(${cell.map((v) => `"${v}"`).join(', ')})`).join(', ')},`);
  return `/// ${model}.\nconst ${model.replace(/\W/g, '_').toUpperCase()}_SIZES: &[Size] = &[\n${rows.join('\n')}\n];\n`;
}

function main(args) {
  const asked = args.indexOf('--table');
  const [flag, model] = asked < 0 ? [] : args.splice(asked, 2);
  if (args.length > 1 || args[0]?.startsWith('-') || (flag && !model)) {
    throw new Error('usage: node scripts/model-drift/runway-sizes.mjs [<openapi.txt>] [--table <model>]');
  }
  const snapshot = readFileSync(args[0] ?? REVIEWED, 'utf8');
  if (model) {
    process.stdout.write(tableFor(snapshot, model));
    return 0;
  }
  const said = check(snapshot, SOURCES.map(({ endpoints, file }) => ({ endpoints, tables: adapterTables(readFileSync(file, 'utf8')) })));
  process.stdout.write(said.length ? `${said.join('\n')}\n` : "Every size table is Runway's.\n");
  return said.length ? 1 : 0;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = main(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(`${error.message}\n`);
    process.exitCode = 2;
  }
}
