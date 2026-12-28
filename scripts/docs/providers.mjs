#!/usr/bin/env node
// providers.mjs: writes what the documents say of the catalog, from models/*.yaml: the tables
// of docs/providers.md and the one in README.md. Nobody types them, so none falls behind.
//
//   node scripts/docs/providers.mjs        after a change in models/
//
// Each table stands between two marks (`<!-- vendors -->`, `<!-- /vendors -->`); the words around
// them are written by hand. `docs.test.mjs` fails while a table says anything else than the catalog.
// No packages: CI runs this on a bare checkout. The catalog's layout is regular enough for that,
// and a file that isn't stops it.
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = fileURLToPath(new URL('../..', import.meta.url));

// ─── Reading the catalog ─────────────────────────────────────────────────────

const plain = (value) => value.replace(/\s+#.*$/, '').trim().replace(/^(["'])(.*)\1$/, '$2');

/** What stands under one of a model's own keys: the rest of its line, and the deeper lines after it. */
function under(block, key) {
  const lines = block.split('\n');
  const at = lines.findIndex((line) => line.startsWith(`    ${key}:`));
  if (at < 0) return '';
  let end = at + 1;
  while (end < lines.length && (/^ {5}/.test(lines[end]) || !lines[end].trim())) end += 1;
  return [lines[at].slice(key.length + 5), ...lines.slice(at + 1, end)].join('\n').replace(/^\s*#.*$/gm, '');
}
const field = (block, key) => plain(under(block, key).split('\n')[0]) || undefined;

function modelOf(block, file) {
  const id = plain(block.slice(0, block.indexOf('\n')));
  const params = under(block, 'params');
  const abilities = under(block, 'capabilities');
  const price = /\bbase_cost_usd: *([\d.]+)/.exec(under(block, 'pricing'))?.[1];
  const seconds = /\bdefault: *([\d.]+)/.exec(/^ {6}duration_seconds:(.*(?:\n {7,}.*)*)/m.exec(params)?.[1] ?? '')?.[1];
  const model = {
    id,
    provider: field(block, 'provider'),
    media: field(block, 'media_type'),
    name: field(block, 'display_name'),
    task: field(block, 'task') ?? 'generate',
    can: (ability) => new RegExp(`\\b${ability}: *true\\b`).test(abilities),
    takes: (param) => new RegExp(`^ {6}${param}:`, 'm').test(params),
    hasRole: (role) => new RegExp(`^ {8}${role}:`, 'm').test(under(block, 'ref_inputs')),
    price: Number(price),
    seconds: Number(seconds),
    retires: field(block, 'retires_at'),
    deprecated: field(block, 'deprecated_at'),
    next: field(block, 'replaced_by'),
    needs: field(block, 'needs_setting'),
  };
  if (!model.provider || !model.media || !model.name || !(model.price >= 0)) throw new Error(`models/${file}: can't read ${id}`);
  return model;
}

/** Every model of models/*.yaml, in the files' order, but for the mock ones. */
function models(root) {
  const dir = join(root, 'models');
  return readdirSync(dir).filter((f) => f.endsWith('.yaml') && f !== 'mock.yaml').sort().flatMap((file) => {
    const text = readFileSync(join(dir, file), 'utf8');
    const read = text.split(/^ {2}- id: /m).slice(1).map((block) => modelOf(block, file));
    const there = text.match(/^\s+media_type: /gm)?.length;
    if (read.length !== there) throw new Error(`models/${file}: read ${read.length} models of ${there}. Keep one "  - id:" line a model.`);
    return read;
  });
}

/** The variables that hold each vendor's key, from the one list of them, which the server reads. */
export function keyVariables(source) {
  const [, list = ''] = /const VENDOR_VARIABLES: [^=]+= &\[\n(.*?)\n\];/s.exec(source) ?? [];
  // An entry may lie over several lines, and one in a comment is none.
  const entries = list.replace(/^\s*\/\/.*$/gm, '').matchAll(/\(\s*"([A-Z0-9_]+)",\s*"providers\.(\w+)\.(api_key|key_id|key_secret)",?\s*\)/g);
  const of = {};
  for (const [, name, provider, what] of entries) ((of[provider] ??= {})[what] ??= []).push(name);
  return (provider) => {
    const { api_key: one, key_id: id, key_secret: secret } = of[provider] ?? {};
    if (one) return one.toReversed().map((name) => `\`${name}\``).join(' or ');
    if (id && secret) return `\`${id[0]}\` and \`${secret[0]}\``;
    throw new Error(`no variable for ${provider}'s key in config/mod.rs`);
  };
}

/** The vendors in the order the website shows them, each with its models. */
export function catalog(root = ROOT) {
  const all = models(root);
  const keyOf = keyVariables(readFileSync(join(root, 'litegen-core/src/config/mod.rs'), 'utf8'));
  const known = JSON.parse(readFileSync(join(root, 'apps/landing/src/config/providers.json'), 'utf8'));
  const missing = [...new Set(all.map((m) => m.provider))].filter((id) => !known.some((p) => p.id === id));
  if (missing.length) throw new Error(`apps/landing/src/config/providers.json has no name for ${missing.join(', ')}`);
  return known.map(({ id, name }) => ({ id, name, key: keyOf(id), models: all.filter((m) => m.provider === id) })).filter((p) => p.models.length);
}

// ─── Saying it ───────────────────────────────────────────────────────────────

const KINDS = [['image', 'pictures'], ['video', 'video'], ['model3d', '3D']];

const list = (words, last = 'and') => (words.length < 2 ? words.join('') : `${words.slice(0, -1).join(', ')} ${last} ${words.at(-1)}`);
const usd = (n) => `$${/\.\d{3}/.test(String(n)) ? n : n.toFixed(2)}`;
const anchor = (name) => name.toLowerCase().replace(/[^\w -]/g, '').replaceAll(' ', '-');

const TASKS = {
  background_swap: 'gives a picture another background', multiview: 'other sides of what a picture shows', segment: 'selects things in a picture',
  video_edit: 'changes a clip', extend: 'makes a clip longer', retake: 'makes a part of a clip anew',
  rig: 'gives a 3D model a skeleton', animate: 'moves a 3D model that has one', texture: 'paints a 3D model anew', remesh: "rebuilds a 3D model's surface",
};
function does(m) {
  if (m.task !== 'generate') {
    if (m.media === 'model3d' && m.task === 'segment') return 'takes a 3D model apart';
    if (!TASKS[m.task]) throw new Error(`${m.id}: say in TASKS what \`${m.task}\` does`);
    return TASKS[m.task];
  }
  if (m.can('background_removal')) return "takes a picture's background away";
  const from = { image: [['text_to_image', 'words'], ['image_to_image', 'pictures']], video: [['text_to_video', 'words'], ['image_to_video', 'pictures']], model3d: [['text_to_3d', 'words'], ['image_to_3d', 'a picture'], ['multiview_to_3d', 'several sides']] }[m.media]
    .filter(([ability]) => m.can(ability)).map(([, word]) => word);
  if (!from.length) throw new Error(`${m.id}: nothing in its capabilities says what it works from`);
  if (m.media === 'image' && !m.can('text_to_image')) return 'changes a picture';
  return `${KINDS.find(([kind]) => kind === m.media)[1]} from ${list(from, 'or')}`;
}

function notes(m) {
  const said = [];
  if (m.retires) said.push(`until ${m.retires}`);
  else if (m.deprecated) said.push('deprecated');
  if (m.next) said.push(`${m.retires ? 'then' : 'rather'} \`${m.next}\``);
  if (m.needs) said.push(`[needs \`${m.needs}\`](provider-config.md#what-a-model-needs-beside-the-key)`);
  return said.join(', ');
}

const row = (cells) => `| ${cells.map((cell) => String(cell).replaceAll('|', '\\|')).join(' | ')} |`;
const table = (heads, rows) => [row(heads), row(heads.map(() => '---')), ...rows.map(row)].join('\n');

/** README.md's table: a line a vendor. */
const vendors = (all) => table(['Vendor', 'Makes', 'Its key', 'Models'], all.map((p) => [
  `[${p.name}](docs/providers.md#${anchor(p.name)})`,
  KINDS.filter(([kind]) => p.models.some((m) => m.media === kind)).map(([, word]) => word).join(', '),
  p.key,
  p.models.length,
]));

/** Models for a job of their own, by what one would look for. */
const JOBS = [
  ['Take the background away', (m) => m.media === 'image' && m.can('background_removal')],
  ['Give a picture another background', (m) => m.task === 'background_swap'],
  ['Make a picture larger at its sides', (m) => m.takes('expand')],
  ['Select things in a picture', (m) => m.media === 'image' && m.task === 'segment'],
  ['Show other sides of a thing', (m) => m.task === 'multiview'],
  ['Pixel art at its own size', (m) => m.can('native_pixel_art')],
  ['Pictures at moments of a clip', (m) => m.hasRole('keyframe')],
  ['Make a clip longer', (m) => m.task === 'extend'],
  ['Change a clip', (m) => m.task === 'video_edit'],
  ['Make a part of a clip anew', (m) => m.task === 'retake'],
  ['A skeleton for a 3D model', (m) => m.task === 'rig'],
  ['An animation for a 3D model', (m) => m.task === 'animate'],
  ['New textures for a 3D model', (m) => m.task === 'texture'],
  ["Rebuild a 3D model's surface", (m) => m.task === 'remesh'],
  ['Take a 3D model apart', (m) => m.media === 'model3d' && m.task === 'segment'],
];
function jobs(all) {
  const every = all.flatMap((p) => p.models);
  const found = JOBS.map(([job, is]) => [job, every.filter(is).map((m) => `\`${m.id}\``).join(', ')]);
  const empty = found.find(([, ids]) => !ids);
  if (empty) throw new Error(`no model does this any more, so take it out of JOBS: ${empty[0]}`);
  return table(['To', 'Models'], found);
}

function overview(all) {
  const count = (p, kind) => p.models.filter((m) => m.media === kind).length || '';
  const sums = KINDS.map(([kind]) => all.reduce((sum, p) => sum + (count(p, kind) || 0), 0));
  return table(['Vendor', 'Its key', ...KINDS.map(([, word]) => word[0].toUpperCase() + word.slice(1))], [
    ...all.map((p) => [`[${p.name}](#${anchor(p.name)})`, p.key, ...KINDS.map(([kind]) => count(p, kind))]),
    ['All', '', ...sums],
  ]);
}

/** Every model, vendor by vendor. */
const every = (all) => all.map((p) => [
  `## ${p.name}`, '', `Key: ${p.key}. In requests: \`${p.id}/…\`.`, '',
  table(['Model', 'Name', 'What it does', 'Price', ''], KINDS.flatMap(([kind]) => p.models.filter((m) => m.media === kind)).map((m) => [
    `\`${m.id}\``, m.name, does(m), usd(m.price) + (m.media === 'video' && m.seconds ? ` for ${m.seconds} s` : ''), notes(m),
  ])),
].join('\n')).join('\n\n');

// ─── Writing it ──────────────────────────────────────────────────────────────

/** `text` with what stands between the marks of `name` replaced. */
export function put(text, name, body) {
  const marks = new RegExp(`(<!-- ${name} -->)[^]*?(<!-- /${name} -->)`, 'g');
  if (text.match(marks)?.length !== 1) throw new Error(`the marks <!-- ${name} --> and <!-- /${name} --> should be there once`);
  return text.replace(marks, (_, before, after) => `${before}\n\n${body}\n\n${after}`);
}

/** The pages this writes in: their path, and what they should say. */
export function pages(root = ROOT) {
  const all = catalog(root);
  const read = (path) => readFileSync(join(root, path), 'utf8');
  return {
    'README.md': put(read('README.md'), 'vendors', vendors(all)),
    'docs/providers.md': put(put(put(read('docs/providers.md'), 'overview', overview(all)), 'jobs', jobs(all)), 'models', every(all)),
  };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  for (const [path, text] of Object.entries(pages())) {
    const same = readFileSync(join(ROOT, path), 'utf8') === text;
    if (!same) writeFileSync(join(ROOT, path), text);
    console.log(`${path}: ${same ? 'as it was' : 'written'}`);
  }
}
