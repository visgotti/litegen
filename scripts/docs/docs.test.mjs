// What the documents say is held to what they speak of: every link, every named section and every
// route is there, the tables of models are the catalog's, and each variable is a setting that
// docs/configuration.md explains. `node --test 'scripts/docs/*.test.mjs'`, on a bare checkout.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { appendFileSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, normalize, relative } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { catalog, keyVariables, pages } from './providers.mjs';

const ROOT = fileURLToPath(new URL('../..', import.meta.url));
const files = (...patterns) => execFileSync('git', ['ls-files', '-z', '--cached', '--others', '--exclude-standard', '--', ...patterns], { cwd: ROOT, encoding: 'utf8', maxBuffer: 1 << 26 })
  .split('\0').filter((file) => file && existsSync(join(ROOT, file)));
const texts = new Map();
const read = (file) => texts.get(file) ?? texts.set(file, readFileSync(join(ROOT, file), 'utf8')).get(file);

// Plans, designs and dated reports are records of their day: what they point to may be gone.
const RECORDS = /^docs\/superpowers\/(plans|specs|research)\/|^docs\/superpowers\/\d{4}-|\/testdata\/|\/snapshots\//;
const DOCUMENTS = files('*.md').filter((file) => !RECORDS.test(file));

/** A document without its code blocks, whose lines are no headings and no links. */
const prose = (file) => read(file).replace(/^( *)(```+|~~~+)[^]*?^\1\2.*$/gm, '');

const anchorsOf = new Map();
/** The anchors of a document's headings, as GitHub makes them. */
function anchors(file) {
  if (anchorsOf.has(file)) return anchorsOf.get(file);
  const found = new Set([...prose(file).matchAll(/<a (?:id|name)="([^"]+)"/g)].map((m) => m[1]));
  const seen = new Map();
  for (const [, heading] of prose(file).matchAll(/^#{1,6} +(.+?) *#*$/gm)) {
    const words = heading.replace(/\[([^\]]*)\]\([^)]*\)/g, '$1').replace(/[`*]/g, '').trim().toLowerCase();
    const anchor = words.replace(/[^\p{L}\p{N}\p{M}_ -]/gu, '').replaceAll(' ', '-');
    const times = seen.get(anchor) ?? 0;
    seen.set(anchor, times + 1);
    found.add(times ? `${anchor}-${times}` : anchor);
  }
  anchorsOf.set(file, found);
  return found;
}

test('every link in the documents leads somewhere', () => {
  assert.ok(DOCUMENTS.length > 40, `only ${DOCUMENTS.length} documents found`);
  const broken = [];
  for (const file of DOCUMENTS) {
    for (const [, target] of prose(file).replace(/`[^`\n]*`/g, '').matchAll(/\]\(<?([^)\s>]+)>?(?: "[^"]*")?\)/g)) {
      if (/^[a-z]+:/i.test(target)) continue;
      const [path, anchor] = target.split('#');
      const to = path ? normalize(join(dirname(file), decodeURIComponent(path))) : file;
      if (!existsSync(join(ROOT, to))) broken.push(`${file}: ${target} (no such file)`);
      else if (anchor && to.endsWith('.md') && !anchors(to).has(anchor)) broken.push(`${file}: ${target} (no such heading)`);
    }
  }
  assert.deepEqual(broken, []);
});

test('every page of docs/ is in its index', () => {
  const index = new Set([...read('docs/README.md').matchAll(/\]\(([\w-]+\.md)\)/g)].map(([, page]) => `docs/${page}`));
  const pages = DOCUMENTS.filter((file) => /^docs\/(?!README)[\w-]+\.md$/.test(file));
  assert.ok(pages.length > 15, `only ${pages.length} pages found`);
  assert.deepEqual(pages.filter((page) => !index.has(page)), []);
});

/** Whether a page has a section of this name: a heading that begins with it, or bold words. */
function named(page, heading) {
  const start = heading.toLowerCase().replace(/[^\p{L}\p{N}_ -]/gu, '').replaceAll(' ', '-');
  return [...anchors(page)].some((anchor) => anchor.startsWith(start)) || read(page).includes(`**${heading}`);
}

test('every document and section that code, templates and messages name is there', () => {
  const broken = [];
  const sources = files('litegen-core/src/*.rs', 'litegen-core/src/**/*.rs', 'litegen-core/migrations/**/*.sql', 'deploy.js', 'deploy/*', 'dashboard/src/**', 'scripts/*.sh', 'scripts/docs/*',
    '*.example*', '.env.*', 'docker-compose*.yml', 'Dockerfile', '.github/**').filter((file) => !/snapshots\//.test(file));
  assert.ok(sources.length > 300, `only ${sources.length} files found`);
  for (const file of sources) {
    // A comment goes on in the next line, behind its mark.
    const text = read(file).replace(/\n\s*(?:\/\/[/!]?|--|#|\*) ?/g, ' ');
    for (const [, page, anchor, heading] of text.matchAll(/(?<![\w./:-])(docs\/[\w./-]+\.md)(?:#([\w-]+)|`?,? \\*"([A-Z][^"\\\n]{3,80})\\*")?/g)) {
      if (!existsSync(join(ROOT, page))) broken.push(`${file}: ${page}`);
      else if (anchor && !anchors(page).has(anchor)) broken.push(`${file}: ${page}#${anchor}`);
      else if (heading && !named(page, heading)) broken.push(`${file}: ${page}, "${heading}"`);
    }
  }
  assert.deepEqual(broken, []);
});

test('every route the documents name is one the API has', () => {
  const routes = Object.entries(JSON.parse(read('sdks/openapi.json')).paths).flatMap(([path, methods]) => {
    const shape = new RegExp(`^${path.replaceAll('.', '\\.').replace(/\{[^}]+\}/g, '[^/]+')}$`);
    return Object.keys(methods).map((method) => ({ method: method.toUpperCase(), shape }));
  });
  const beside = ['/metrics', '/mcp', '/admin/mcp', '/openapi.json']; // served, and no part of the document
  const missing = new Set();
  let named = 0;
  const look = (file, method, path) => {
    named += 1;
    if (!beside.includes(path) && !routes.some((route) => route.method === method && route.shape.test(path))) missing.add(`${method} ${path} (${file})`);
  };
  for (const file of DOCUMENTS.filter((f) => /^(docs\/(?!superpowers\/)|[A-Z]+\.md$)/.test(f))) {
    // What litegen asks of each vendor stands in a table there.
    const text = file === 'docs/provider-config.md' ? read(file).replace(/^\|.*$/gm, '') : read(file);
    for (const match of text.matchAll(/\b(GET|POST|PUT|PATCH|DELETE)\s+((?:\/(?:[\w{}.$:-]|<[^<>\n]+>)+)+)/g)) {
      if (/^\/?[…*]/.test(text.slice(match.index + match[0].length))) continue; // `/v1/auth/…`: several of them
      look(file, match[1], match[2].replace(/[.:]$/, ''));
    }
    for (const command of text.split(/\bcurl /).slice(1).map((rest) => rest.split('```')[0])) {
      const [, path] = /\/\/localhost:4000(\/(?:<[^<>\n]+>|[^\s"'?`<])*)/.exec(command) ?? [];
      if (path) look(file, /-\w*X ?(\w+)/.exec(command)?.[1] ?? (/(^| )(-d|--data\S*) /.test(command) ? 'POST' : 'GET'), path);
    }
  }
  assert.ok(named > 400, `only ${named} routes found`);
  assert.deepEqual([...missing], []);
});

test('the tables of models are the catalog\'s', () => {
  const stale = Object.entries(pages()).filter(([file, text]) => read(file) !== text).map(([file]) => file);
  assert.deepEqual(stale, [], 'models/ has changed: run `node scripts/docs/providers.mjs`');
});

test("a vendor's variable is read however its line in the server's list is laid out", () => {
  const vendors = '    ("ONE_API_KEY", "providers.one.api_key"),\n    // ("OLD_API_KEY", "providers.one.api_key"), gone since May\n    (\n        "TWO_API_KEY",\n        "providers.two.api_key",\n    ),';
  const keyOf = keyVariables(`const VENDOR_VARIABLES: &[(&str, &str)] = &[\n${vendors}\n];\n`);
  assert.deepEqual([keyOf('one'), keyOf('two')], ['`ONE_API_KEY`', '`TWO_API_KEY`']);
});

test('the README counts the vendors and models there are', () => {
  const all = catalog();
  const models = all.reduce((sum, vendor) => sum + vendor.models.length, 0);
  const readme = read('README.md');
  assert.deepEqual([...new Set([...readme.matchAll(/(\d+) vendors/g)].map((m) => Number(m[1])))], [all.length]);
  const [, over] = /over (\d+) models/.exec(readme) ?? [];
  assert.ok(Number(over) <= models && models < Number(over) + 100, `"over ${over} models", and there are ${models}`);
});

// Names that are no setting of litegen's, by who reads them instead.
const NOT_SETTINGS = [
  /^LITEGEN_(API_KEY|ADMIN_KEY|AUTH|BASE_URL|MCP_URL|TOKEN)$/, // clients, in examples
  /^LITEGEN_(IMAGE|PORT|DOMAIN|BUILD_CA|PUBLIC_BASE_URL|MASTER_KEY|COMMIT)$/, // compose and the image's build
  /^LITEGEN_(CADDYFILE|SHARED_\w+|DEPLOY_\w+|EDGE_ALIAS|SYNC_\w+|NIGHTLY_BACKUP)$/, // deploy.js
  /^LITEGEN_(\w+_TEST_\w+|E2E_\w+|LIVE_\w+)$/, // the tests
  /^LITEGEN_(APP_KEY|MASTER_SECRET|_STORAGE_ACCESS_MODE)$/, // made up, or a mistake shown, in examples
];

test('every variable the documents name is explained in docs/configuration.md', () => {
  // A row of a table there explains the names in its first cell. `LITEGEN__MCP__*` stands for all that begin so.
  const rows = [...read('docs/configuration.md').matchAll(/^\|([^|\n]+)\|/gm)].flatMap(([, cell]) => cell.match(/LITEGEN_[A-Z0-9_]+\*?/g) ?? []);
  const explained = (name) => rows.some((row) => (row.endsWith('*') ? name.startsWith(row.slice(0, -1)) : row === name));
  assert.ok(rows.length > 30, `only ${rows.length} rows found`);
  const missing = new Map();
  for (const file of [...DOCUMENTS.filter((f) => !f.startsWith('.claude/')), ...files('.env.*', '*.example.yaml', 'docker-compose*.yml')]) {
    for (const [name] of read(file).matchAll(/\bLITEGEN_[A-Z0-9_]*[A-Z0-9]\b/g)) {
      if (!explained(name) && !NOT_SETTINGS.some((known) => known.test(name))) missing.set(name, relative(ROOT, join(ROOT, file)));
    }
  }
  assert.deepEqual([...missing].map(([name, file]) => `${name} (${file})`), []);
});

test('the first command leaves a .env alone that is there', () => {
  // Gone through once more, it would replace the only key that reads the vendor keys somebody has saved.
  const making = DOCUMENTS.flatMap((file) => [...read(file).matchAll(/^.*\bsed -e (?:.*\\\n)*.*\.env\.example > \.env\)$/gm)].map(([command]) => [file, command]));
  assert.ok(making.length >= 3, `only ${making.length} of them found`);
  for (const [file, command] of making) {
    const folder = mkdtempSync(join(tmpdir(), 'first-command-'));
    try {
      const run = () => { execFileSync('bash', ['-ec', command], { cwd: folder }); return readFileSync(join(folder, '.env'), 'utf8'); };
      writeFileSync(join(folder, '.env.example'), read('.env.example'));
      assert.match(run(), /^LITEGEN__SECRETS_KEY=.{44}$/m, file);
      appendFileSync(join(folder, '.env'), 'OPENAI_API_KEY=sk-mine\n');
      const kept = readFileSync(join(folder, '.env'), 'utf8');
      assert.ok(run() === kept, `${file}: the second time it made another`);
    } finally {
      rmSync(folder, { recursive: true });
    }
  }
  // Nor does a copy that a page or a message tells of go over one with secrets in it.
  const over = [...DOCUMENTS, ...files('docker-compose*.yml', 'deploy.js', '.env.*', 'deploy/*')].filter((file) => /\bcp \.env\.\S+ \.env/.test(read(file)));
  assert.deepEqual(over, [], '`cp -n` leaves a file that is there');
});

test('what .env says of a setting holds in the compose stack', () => {
  // Every line of .env reaches the container, and what `environment:` says beats it. So a setting there takes what .env has,
  // but for the two that the published port and the health check go by.
  const [, block = ''] = /^ {2}litegen:\n[^]*?^ {4}environment:\n((?: {6}.*\n)+)/m.exec(read('docker-compose.yml')) ?? [];
  const settled = Object.fromEntries([...block.matchAll(/^ {6}([A-Z]\w*): "(.*)"$/gm)].map(([, name, value]) => [name, value]));
  const { LITEGEN__SERVER__HOST: host, LITEGEN__SERVER__PORT: port, ...rest } = settled;
  assert.deepEqual([host, port], ['0.0.0.0', '4000'], 'anything else in .env, and nobody reaches the container');
  assert.ok(Object.keys(rest).length >= 4, JSON.stringify(settled));
  for (const [name, value] of Object.entries(rest)) assert.ok(value.startsWith(`\${${name}:-`), `${name} is ${value}, whatever .env says`);
  assert.equal(rest.RUST_LOG, '${RUST_LOG:-}', 'any other value beats LITEGEN__OBSERVABILITY__LOG_LEVEL');
});
