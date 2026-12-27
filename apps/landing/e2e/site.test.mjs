/**
 * The built site as a search engine, a chat's link preview and a visitor
 * without script get it: the static export's files, read as they are.
 *
 * Run after a build, as reference-page.test.mjs: `npm run build && npm run
 * test:built`. LANDING_EXPORT_DIR names another folder than `out`.
 */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { readCatalog } from '../scripts/catalog.mjs';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const EXPORT = join(ROOT, process.env.LANDING_EXPORT_DIR || 'out');
const SITE = process.env.NEXT_PUBLIC_SITE_URL || 'https://litegen.ai';
const LOCALES = ['en', 'es'];
const PAGES = LOCALES.flatMap((locale) => [`/${locale}`, `/${locale}/reference`]);

function read(path) {
  const file = join(EXPORT, path);
  assert.ok(existsSync(file), `${file} is missing: run \`npm run build\` first`);
  return readFileSync(file, 'utf8');
}
const text = (html) => html.replaceAll('<!-- -->', '').replace(/&(amp|lt|gt|quot|#x27);/g, (_, e) => ({ amp: '&', lt: '<', gt: '>', quot: '"', '#x27': "'" })[e]);
const htmlOf = (page) => read(`${page}.html`);
/** The `content` of a <meta>, by its name or property. */
const meta = (html, name) => text(new RegExp(`<meta (?:name|property)="${name}" content="([^"]*)"`).exec(html)?.[1] ?? '(none)');
const titleOf = (html) => text(/<title>([^<]*)<\/title>/.exec(html)?.[1] ?? '(none)');
const linksOf = (html) => [...html.matchAll(/<a [^>]*?href="([^"]*)"/g)].map(([, href]) => text(href));

test('each page says of itself, and not of another, what a search engine or a shared link shows', () => {
  const titles = new Set();
  for (const page of PAGES) {
    const html = htmlOf(page);
    const title = titleOf(html);
    titles.add(title);
    const description = meta(html, 'description');
    assert.ok(description.length > 50 && description.length <= 160, `${page}: ${description.length} characters: ${description}`);
    assert.deepEqual([meta(html, 'og:title'), meta(html, 'twitter:title')], [title, title], page);
    assert.deepEqual([meta(html, 'og:description'), meta(html, 'twitter:description')], [description, description], page);
    assert.equal(meta(html, 'og:url'), `${SITE}${page}`);
    assert.match(html, new RegExp(`<link rel="canonical" href="${SITE}${page}"/>`), page);
    // The same page in each language, and where to send everybody else.
    const rest = page.replace(/^\/\w+/, '');
    const others = Object.fromEntries([...html.matchAll(/<link rel="alternate" hrefLang="([\w-]+)" href="([^"]+)"\/>/g)].map(([, lang, href]) => [lang, href]));
    assert.deepEqual(others, { en: `${SITE}/en${rest}`, es: `${SITE}/es${rest}`, 'x-default': `${SITE}/en${rest}` }, page);
    assert.equal([...html.matchAll(/<h1[ >]/g)].length, 1, `${page} has one first heading`);
  }
  assert.equal(titles.size, PAGES.length, [...titles].join('\n'));
});

test('the reference is found: in the site map, and from every page', () => {
  const map = read('sitemap.xml');
  const urls = [...map.matchAll(/<loc>([^<]+)<\/loc>/g)].map(([, url]) => url.replace(SITE, ''));
  assert.deepEqual(urls.filter((url) => url !== '/3d-converter/').sort(), [...PAGES].sort());
  for (const page of PAGES) {
    const locale = page.slice(1, 3);
    assert.ok(linksOf(htmlOf(page)).some((href) => href.startsWith(`/${locale}/reference#models`)), page);
  }
});

test('every link inside the site leads somewhere', () => {
  const missing = [];
  for (const page of [...PAGES, '/404']) {
    const html = htmlOf(page);
    for (const href of new Set(linksOf(html))) {
      // The converter's page isn't one of this build's.
      if (/^(?:https?:|mailto:)/.test(href) || href === '/3d-converter/') continue;
      const [path, hash] = href.split('#');
      const target = path || page;
      const file = existsSync(join(EXPORT, `${target}.html`)) ? `${target}.html` : target;
      if (!existsSync(join(EXPORT, file)) || (hash && !text(read(file)).includes(`id="${decodeURIComponent(hash)}"`))) missing.push(`${page}: ${href}`);
    }
  }
  assert.deepEqual(missing, []);
});

test('the pages say how many models there are, as the catalog has them, and that they make 3D too', () => {
  const rows = readCatalog();
  const vendors = new Set(rows.map((row) => row.provider)).size;
  for (const page of PAGES) {
    const said = meta(htmlOf(page), 'description');
    assert.match(said, new RegExp(`\\b${rows.length}\\b`), page);
    assert.match(said, /3D/, page);
  }
  for (const locale of LOCALES) {
    const words = text(htmlOf(`/${locale}`)).replace(/<script[\s\S]*?<\/script>/g, '').replace(/<[^>]+>/g, ' ');
    assert.match(words, new RegExp(`\\b${rows.length} model`), locale);
    assert.match(words, new RegExp(`\\b${vendors}\\b`), locale);
  }
});

test('the 3D converter is linked, and in the site map, where it goes out with the site, and only there', () => {
  // deploy.js sets it for the build, with LITEGEN_DEPLOY_CONVERTER=true.
  const published = process.env.NEXT_PUBLIC_CONVERTER === 'true';
  for (const page of PAGES) assert.equal(linksOf(htmlOf(page)).includes('/3d-converter/'), published, page);
  assert.equal(read('sitemap.xml').includes('/3d-converter/</loc>'), published);
});

test('an address nobody has gets a page with a title, and the way back and to the reference', () => {
  const html = read('404.html');
  assert.match(titleOf(html), /not found.*LiteGen/i);
  const links = linksOf(html);
  assert.ok(links.includes('/en') && links.includes('/en/reference'), links.join(' '));
  assert.match(html, /<meta name="robots" content="noindex/);
  // A browser asks for this one whatever the pages say.
  assert.equal(readFileSync(join(EXPORT, 'favicon.ico')).subarray(0, 4).toString('hex'), '00000100');
});

test('the REST reference begins with where to send a request, how to sign it and what an error is', () => {
  for (const locale of LOCALES) {
    const html = text(htmlOf(`/${locale}/reference`));
    const rest = html.slice(html.indexOf('id="rest"'));
    const intro = rest.slice(0, rest.indexOf('type="search"'));
    for (const said of ['http://localhost:4000', 'Authorization: Bearer', '"code"', 'Idempotency-Key', 'webhook_url', 'docs/errors.md', 'docs/management-api.md', 'docs/api.md']) {
      assert.ok(intro.includes(said), `${locale}: ${said}`);
    }
  }
});

test('the home page leaves the catalog on the server: its scripts stay small', () => {
  const scripts = [...new Set([...htmlOf('/en').matchAll(/src="(\/_next\/static\/[^"]+\.js)"/g)].map(([, src]) => src))];
  const bytes = scripts.map((src) => readFileSync(join(EXPORT, decodeURIComponent(src))).length).reduce((a, b) => a + b, 0);
  assert.ok(scripts.length > 3 && bytes < 900_000, `${scripts.length} scripts of ${bytes} bytes`);
});
