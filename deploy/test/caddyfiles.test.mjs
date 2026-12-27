// What the Caddyfiles say, held to what says the same thing elsewhere: litegen,
// when it serves the dashboard itself, and the site's files for Cloudflare Pages.
// How a real Caddy answers by them is in caddy/.
// Run: npm run test:deploy
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const DEPLOY_DIR = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const FILES = readdirSync(DEPLOY_DIR).filter((f) => f.startsWith('Caddyfile'));
/** A Caddyfile without its comments and empty lines. */
const read = (file) => readFileSync(join(DEPLOY_DIR, file), 'utf8').replace(/^\s*(?:#.*)?\n/gm, '');

/** The site block that serves the dashboard, without its address. */
const dashboardBlock = (file) => {
  const blocks = read(file).split(/^(?=\S.*\{$)/m).filter((block) => block.includes('/srv/app'));
  assert.equal(blocks.length, 1, file);
  return blocks[0].split('\n').slice(1);
};

/** A `const NAME: &str = "…";` of a Rust file, a `\` at a line's end and the blanks after it left out. */
const rustText = (path, name) => {
  const source = readFileSync(resolve(DEPLOY_DIR, '..', path), 'utf8');
  const [, text] = new RegExp(`const ${name}: &str = "((?:[^"\\\\]|\\\\\\n)*)";`).exec(source) ?? assert.fail(`no ${name} in ${path}`);
  return text.replace(/\\\n\s*/g, '');
};

test('the dashboard has the same content policy from Caddy as from litegen', () => {
  const policy = rustText('litegen-core/src/api/dashboard.rs', 'POLICY');
  assert.match(policy, /^default-src 'self'; .*frame-ancestors 'none'$/);
  assert.equal(FILES.length, 2);
  for (const file of FILES) {
    const said = read(file).match(/^\s*Content-Security-Policy ".*"$/gm).map((line) => line.trim());
    assert.deepEqual(said, [`Content-Security-Policy "${policy}"`], file);
  }
});

test('both Caddyfiles serve the dashboard in the same way', () => {
  const [one, other] = FILES.map(dashboardBlock);
  assert.deepEqual(one, other);
});

test('the site is kept as long by browsers from Cloudflare Pages as from Caddy, and has the same addresses', () => {
  const site = (file) => readFileSync(resolve(DEPLOY_DIR, '..', 'apps/landing/public', file), 'utf8').replace(/^\s*(?:#.*)?\n/gm, '');
  // `/path`, then its headers, each on an indented line.
  const pages = Object.fromEntries(site('_headers').split(/^(?=\S)/m).map((rule) => {
    const [path, ...headers] = rule.trim().split('\n');
    return [path, Object.fromEntries(headers.map((line) => line.trim().split(/:\s*/)))];
  }));
  const caddy = read('Caddyfile').split(/^(?=\S.*\{$)/m).find((block) => block.startsWith('litegen.ai {'));
  const caddySays = (pattern) => caddy.match(pattern)?.[1] ?? assert.fail(`${pattern} isn't in the Caddyfile`);
  assert.equal(pages['/_next/static/*']?.['Cache-Control'], caddySays(/header @built Cache-Control "(.*)"/));
  assert.equal(pages['/logos/*']?.['Cache-Control'], caddySays(/header \/logos\/\* Cache-Control "(.*)"/));
  assert.equal(pages['/:locale/opengraph-image']?.['Content-Type'], caddySays(/opengraph-image Content-Type "(.*)"/));
  // Pages itself has a page asked for again each time; two rules for one header would be joined into one value.
  assert.deepEqual(pages['/*'], Object.fromEntries([...caddySays(/header \{\n([^}]*)\}/).matchAll(/^\s*(\S+) "(.*)"$/gm)].map(([, name, value]) => [name, value])));
  const redirects = site('_redirects').trim().split('\n').map((line) => line.split(/\s+/).slice(0, 2));
  assert.deepEqual(redirects, [...caddy.matchAll(/^\s*redir (\/\S*) (\S+)$/gm)].map(([, from, to]) => [from, to]));
});
