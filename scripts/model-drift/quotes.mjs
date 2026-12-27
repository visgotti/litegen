#!/usr/bin/env node
// Quoted vendor strings in models/*.yaml, checked against the pages they cite.
//
// Catalog comments quote the vendor verbatim beside `# @see <url> (date)`:
// prices ("$0.17 per second at 720p"), bounds, enum lists, deprecation rows.
// When a vendor changes a price or a rule, its page stops containing the old
// words. This script fetches every cited page once and checks that each quote
// in a comment block still appears on one of the pages that block cites, so a
// price or contract change shows up without anyone re-reading the pages.
//
//   node scripts/model-drift/quotes.mjs [--provider a,b] [--json] [--known file]
//
// A comment block is a run of full-line comments; its quotes are the "…"
// (or “…”) spans in it, its pages the `@see` URLs in it. A quote is split at
// an ellipsis (… or ...), and each fragment of 8 or more characters must
// appear on one of the block's pages, compared after normalizing both sides
// (case, whitespace, markdown emphasis and backticks, backslash escapes,
// dashes and curly quotes; HTML tags and entities; JSON as its strings).
//
// Exit codes, as check.mjs: 0 every quote found (or listed in the known
// file) · 1 a quote is no longer on its pages (the vendor changed it: read the
// page, then fix the row and the quote) · 2 a cited page failed (moved or
// dead: find where it went and fix the `@see`), or a bad command line.
//
// The known file (default scripts/model-drift/quotes-known.txt) lists quotes a
// script cannot verify, one per line: `<model id> | <fragment>  # why`. A
// fragment found again, or a row gone, is reported as stale so the list
// shrinks.
//
// Two lists come with the report and don't change the exit code: the priced
// rows whose price nothing compares with the vendor's (no figure in a checked
// quote, and no price source in providers/<provider>.mjs), and the quotes in
// blocks that cite no page. test/definitions.test.mjs keeps the first empty.
import { readdirSync, readFileSync, existsSync } from 'node:fs';
import { join, dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';
import { httpFetch, loadDefinitions, loadRegistry, selectProviders } from './lib.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const MIN_FRAGMENT = 8;

// ─── Normalizing ─────────────────────────────────────────────────────────────

const ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ', mdash: '—', ndash: '–', hellip: '…', rsquo: '’', lsquo: '‘', ldquo: '“', rdquo: '”', times: '×' };
const decodeEntities = (s) =>
  s.replace(/&(#x[0-9a-f]+|#\d+|[a-z]+);/gi, (m, e) => {
    if (e[0] === '#') return String.fromCodePoint(e[1].toLowerCase() === 'x' ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10));
    return ENTITIES[e.toLowerCase()] ?? m;
  });

/** A markdown link as its text: `[text](url)` → `text` (the url is not prose). */
const unlink = (s) => String(s).replace(/\[([^\]]*)\]\([^)]*\)/g, '$1');

/**
 * The comparable form of a quote or a page: lower case, plain punctuation,
 * single spaces; markdown emphasis, backticks, links and table pipes gone, and
 * no space before closing punctuation (inline HTML tags leave one).
 */
export function normalize(s) {
  return unlink(s)
    // Markdoc / Liquid tags ({% sup /%}) are markup, not prose.
    .replace(/\{%[^%]*%\}/g, '')
    .toLowerCase()
    .replace(/[‘’]/g, "'")
    .replace(/[“”]/g, '"')
    .replace(/[–—−]/g, '-')
    .replace(/ /g, ' ')
    .replace(/\\([\\`*_{}[\]()#+\-.!|$<>~])/g, '$1')
    .replace(/[`*|]/g, ' ')
    .replace(/\s+/g, ' ')
    .replace(/ ([,.;:!?)\]])/g, '$1')
    .replace(/([([]) /g, '$1')
    // A comment wraps lines anywhere: CJK text has no spaces between
    // characters, and a word hyphenated at a line break has none after it.
    .replace(new RegExp(`(${CJK}) (?=${CJK})`, 'gu'), '$1')
    .replace(/(\w)- (?=\w)/g, '$1-')
    .trim();
}

const CJK = '[\\u3000-\\u303f\\u3400-\\u9fff\\uff00-\\uffef]';

/** Every string value in a JSON document, as one text. */
function jsonStrings(doc) {
  const out = [];
  const visit = (n) => {
    if (typeof n === 'string') out.push(n);
    else if (Array.isArray(n)) n.forEach(visit);
    else if (n && typeof n === 'object') {
      for (const [k, v] of Object.entries(n)) {
        out.push(k);
        visit(v);
      }
    }
  };
  visit(doc);
  return out.join('\n');
}

/** A fetched page as searchable text: JSON as its keys and strings, HTML without tags, the rest as is. */
export function pageText(body, contentType = '') {
  const text = String(body ?? '');
  const trimmed = text.trimStart();
  if (/json/i.test(contentType) || trimmed.startsWith('{') || trimmed.startsWith('[')) {
    try {
      return normalize(`${jsonStrings(JSON.parse(text))}\n${text}`);
    } catch {
      // not JSON after all
    }
  }
  if (/html/i.test(contentType) || /^<(!doctype|html)/i.test(trimmed)) {
    // Some pages carry their content in script data, tags and all, as JSON: it
    // is read once as it stands and once with its escapes undone and its tags gone.
    const data = tagless(text.replace(/\\u([0-9a-f]{4})/gi, (_, code) => String.fromCharCode(parseInt(code, 16))));
    return normalize([untag(text), text, data].map(decodeEntities).join('\n'));
  }
  // Markdown can embed HTML (MDX tables); source files (an SDK's doc
  // comments) start lines with comment markers, which are not prose.
  const plain = text.replace(/^[ \t]*(?:\/\/+|\*|#)[ \t]?/gm, '');
  return normalize(/<\/?[a-z][^>]*>/i.test(plain) ? `${decodeEntities(untag(plain))}\n${plain}` : plain);
}

/** HTML as text: scripts and styles dropped, and what `tagless` drops. */
const untag = (html) => tagless(html.replace(/<script[\s\S]*?<\/script>/gi, ' ').replace(/<style[\s\S]*?<\/style>/gi, ' '));

/** Text without its tags: block tags as spaces, inline ones (code, strong, a, span) as nothing. A bare `<` ("1536² < P") is no tag. */
const tagless = (html) =>
  html
    .replace(/<\/?(?:p|div|br|li|ul|ol|tr|td|th|table|thead|tbody|h[1-6]|section|article|pre|blockquote|dd|dt|dl|figure|figcaption)\b[^>]*>/gi, ' ')
    .replace(/<[/!]?[a-z-][^<>]*>/gi, '');

// ─── Reading the catalog ─────────────────────────────────────────────────────

/** A cited URL as fetched: no fragment, no trailing punctuation or angle brackets. */
export const fetchUrl = (u) => u.replace(/^<|>$/g, '').replace(/[),.;:'"]+$/, '').replace(/#.*$/, '');

/**
 * The fragments of a quote worth checking: links elided as `[text](…)`
 * unwrapped, split at an ellipsis (`…`, `...`, `[…]`, `(…)`), normalized,
 * stray brackets and separators trimmed from each end, at least MIN_FRAGMENT
 * characters.
 */
export const fragments = (quote) =>
  unlink(quote.replace(/\]\(…\)/g, '](x)'))
    .split(/\[…\]|\(…\)|\[\.\.\.\]|\(\.\.\.\)|…|\.\.\./)
    .map((f) => normalize(f).replace(/^[\s\])}>,;:.·-]+/, '').replace(/[\s[({<,;:·-]+$/, ''))
    .filter((f) => f.length >= MIN_FRAGMENT);

const rowId = (line) => line?.match(/^\s*-\s+id:\s*(\S+)/)?.[1].replace(/^["']|["']$/g, '');
const isComment = (line) => /^\s*#/.test(line ?? '');

/**
 * The runs of full-line comments in a catalog file: { file, line, model, text,
 * urls }. `model` is the row a block belongs to: the row that starts right
 * after a block above a `- id:` line, else the row it sits in.
 */
function* commentBlocks(text, file) {
  const lines = text.split('\n');
  // Above the first row, a block belongs to the file header.
  let model = `${file.replace(/^.*\//, '').replace(/\.ya?ml$/, '') || 'catalog'}/(header)`;
  for (let i = 0; i < lines.length; i++) {
    model = rowId(lines[i]) ?? model;
    if (!isComment(lines[i])) continue;
    const start = i;
    while (isComment(lines[i + 1])) i++;
    const body = lines.slice(start, i + 1).map((l) => l.replace(/^\s*#\s?/, '')).join(' ');
    const urls = [...new Set([...body.matchAll(/@see\s+<?(https:\/\/[^\s>]+)/g)].map((m) => fetchUrl(m[1])))];
    yield { file, line: start + 1, model: rowId(lines[i + 1]) ?? model, text: body, urls };
  }
}

/** The "…" and “…” spans of a text that hold something to check. Marks are paired first, so a short quote can't shift the ones after it. */
const quotesIn = (text) =>
  [...text.matchAll(/"([^"]*)"|“([^”]*)”/g)].map((m) => m[1] ?? m[2]).map((quote) => ({ quote, fragments: fragments(quote) })).filter((q) => q.fragments.length);

/** Every quote in a catalog file's comment blocks that cite a page: { file, line, model, urls, quote, fragments }. */
export const extractQuotes = (text, file = '') =>
  [...commentBlocks(text, file)].filter((b) => b.urls.length).flatMap(({ text: body, ...block }) => quotesIn(body).map((q) => ({ ...block, ...q })));

/** The quotes in the blocks that cite no page, which nothing checks: { file, line, model, quote }. */
export const uncitedQuotes = (text, file = '') =>
  [...commentBlocks(text, file)].filter((b) => !b.urls.length).flatMap(({ line, model, text: body }) => quotesIn(body).map(({ quote }) => ({ file, line, model, quote })));

// ─── Prices nothing watches ──────────────────────────────────────────────────

/** The rows of a catalog file that charge something. */
export function pricedRows(text) {
  const rows = new Set();
  let model;
  for (const line of text.split('\n')) {
    model = rowId(line) ?? model;
    if (!model || isComment(line)) continue;
    if ([...line.matchAll(/\b(?:[a-z_]+_)?usd:\s*(\d[\d.]*)/g)].some((m) => Number(m[1]) > 0)) rows.add(model);
  }
  return [...rows];
}

/** A price in a vendor's words: an amount of money, a count of credits or points, or "5 per request". */
const FIGURE = /[$€¥]\s?\d|\d[\d,.]*\s*(?:(?:usd|cny|rmb|cents?|credits?|points?)\b|元|积分)|\d\s+per\s/i;

// What a credit costs ("1 credit = $0.01"). It is no row's price: the credits a row charges change without it.
const MONEY = '(?:(?:usd|cny) ?|[$€¥] ?)\\d[\\d.,]*(?: (?:usd|cny))?';
const CREDIT_COST = new RegExp(`(?:[\\d.,]+|one|a) (?:credit|point)s? (?:=|≈|costs?|equals?) ${MONEY}|${MONEY} per (?:credit|point)\\b`, 'g');

/**
 * The rows whose price nothing compares with the vendor's: no quote that is
 * checked holds a figure, and no source of the provider's definition reads
 * their price (`prices`: true for every row it maps, or the ids it prices).
 * A row whose vendor publishes no price is noted in `unpublishedPrices`.
 */
export function unwatchedPrices({ rows, quotes, known = [], definitions = [] }) {
  const unverifiable = new Set(known.map((k) => `${k.model} | ${k.fragment}`));
  const watched = new Set(quotes.filter((q) => q.fragments.some((f) => FIGURE.test(f.replace(CREDIT_COST, '')) && !unverifiable.has(`${q.model} | ${f}`))).map((q) => q.model));
  for (const d of definitions) {
    for (const s of d.sources) for (const id of s.prices === true ? Object.keys(d.models) : (s.prices ?? [])) watched.add(id);
    for (const id of Object.keys(d.unpublishedPrices ?? {})) watched.add(id);
  }
  return rows.filter((id) => !watched.has(id));
}

// ─── Checking ────────────────────────────────────────────────────────────────

/**
 * Parse the known file: `<model> | <fragment>  # why` lines. The comment
 * needs two spaces before its `#` (a normalized fragment never holds two),
 * so a fragment may contain a `#` of its own.
 */
export function parseKnown(text) {
  return String(text)
    .split('\n')
    .map((l) => l.replace(/ {2,}#.*$/, '').trim())
    .filter((l) => l && !l.startsWith('#'))
    .map((l) => {
      const at = l.indexOf(' | ');
      if (at < 0) throw new Error(`known-quotes line has no " | ": ${l}`);
      return { model: l.slice(0, at).trim(), fragment: normalize(l.slice(at + 3)) };
    });
}

/**
 * Check every quote against its block's pages.
 * @param pages Map url → { ok, text?, error? }
 * @returns {{ found, missing, unchecked, known, stale, failedUrls }}
 */
export function verify(quotes, pages, known = []) {
  const knownKey = new Set(known.map((k) => `${k.model} | ${k.fragment}`));
  const used = new Set();
  const result = { found: [], missing: [], unchecked: [], known: [], stale: [], failedUrls: [] };
  for (const q of quotes) {
    const texts = q.urls.map((u) => pages.get(u)).filter((p) => p?.ok).map((p) => p.text);
    if (!texts.length) {
      result.unchecked.push(q);
      continue;
    }
    const absent = q.fragments.filter((f) => !texts.some((t) => t.includes(f)));
    if (!absent.length) {
      for (const f of q.fragments) if (knownKey.has(`${q.model} | ${f}`)) result.stale.push({ model: q.model, fragment: f, why: 'found again' });
      result.found.push(q);
      continue;
    }
    const unknown = absent.filter((f) => !knownKey.has(`${q.model} | ${f}`));
    absent.filter((f) => knownKey.has(`${q.model} | ${f}`)).forEach((f) => used.add(`${q.model} | ${f}`));
    if (unknown.length) result.missing.push({ ...q, absent: unknown });
    else result.known.push(q);
  }
  const quoted = new Set(quotes.flatMap((q) => q.fragments.map((f) => `${q.model} | ${f}`)));
  for (const k of known) {
    const key = `${k.model} | ${k.fragment}`;
    if (!quoted.has(key)) result.stale.push({ ...k, why: 'no such quote in the catalog any more' });
  }
  for (const [url, p] of pages) if (!p.ok) result.failedUrls.push({ url, error: p.error });
  return result;
}

/** Fetch every url once, one host at a time per host (vendors rate-limit bursts), `hosts` hosts at once. */
export async function fetchPages(urls, { fetchImpl = httpFetch, hosts = 6, gapMs = 300 } = {}) {
  const byHost = new Map();
  for (const u of urls) {
    const host = new URL(u).host;
    if (!byHost.has(host)) byHost.set(host, []);
    byHost.get(host).push(u);
  }
  const pages = new Map();
  const queue = [...byHost.values()];
  const worker = async () => {
    while (queue.length) {
      const list = queue.shift();
      for (const [n, url] of list.entries()) {
        if (n > 0 && gapMs) await new Promise((r) => setTimeout(r, gapMs));
        try {
          const res = await fetchImpl(url, { timeoutMs: 60_000 });
          if (res.status >= 400) {
            pages.set(url, { ok: false, error: `HTTP ${res.status}` });
            continue;
          }
          let text = pageText(res.body, res.contentType);
          // An HTML docs page with no extension often has a markdown twin
          // (`<page>.md`) holding the text its script renders.
          const html = /html/i.test(res.contentType ?? '') || /^\s*<(!doctype|html)/i.test(res.body ?? '');
          if (html && !/\.[a-z0-9]+$/i.test(new URL(url).pathname)) {
            const twin = new URL(url);
            twin.pathname = twin.pathname.replace(/\/$/, '') + '.md';
            try {
              const md = await fetchImpl(twin.href, { timeoutMs: 60_000 });
              if (md.status < 400 && !/^\s*<(!doctype|html)/i.test(md.body ?? '')) text += `\n${pageText(md.body, md.contentType)}`;
            } catch {
              // no twin: the HTML is all there is
            }
          }
          pages.set(url, { ok: true, text });
        } catch (e) {
          pages.set(url, { ok: false, error: `fetch failed: ${e.message}` });
        }
      }
    }
  };
  await Promise.all(Array.from({ length: Math.min(hosts, queue.length) }, worker));
  return pages;
}

/** What `read(text, file)` finds in every models/*.yaml (mock skipped), optionally only in some providers' files. */
export const inCatalog = (modelsDir, read, only) =>
  readdirSync(modelsDir)
    .filter((f) => f.endsWith('.yaml') && f !== 'mock.yaml')
    .filter((f) => !only || only.includes(f.replace(/\.yaml$/, '')))
    .sort()
    .flatMap((f) => read(readFileSync(join(modelsDir, f), 'utf8'), `models/${f}`));

/** A filter that names no provider, or an unknown one, is refused (`usage`) before a page is fetched. */
export async function checkQuotes({ modelsDir, definitions = [], only, knownFile, fetchImpl }) {
  selectProviders(loadRegistry(modelsDir), definitions, only);
  const quotes = inCatalog(modelsDir, extractQuotes, only);
  const allKnown = knownFile && existsSync(knownFile) ? parseKnown(readFileSync(knownFile, 'utf8')) : [];
  const known = allKnown.filter((k) => !only || only.includes(k.model.split('/')[0]));
  const pages = await fetchPages([...new Set(quotes.flatMap((q) => q.urls))], { fetchImpl });
  const result = verify(quotes, pages, known);
  const exitCode = result.failedUrls.length ? 2 : result.missing.length ? 1 : 0;
  const unwatched = unwatchedPrices({ rows: inCatalog(modelsDir, pricedRows, only), quotes, known, definitions });
  return { exitCode, quotes: quotes.length, pages: pages.size, ...result, unwatched, uncited: inCatalog(modelsDir, uncitedQuotes, only) };
}

const short = (s, n = 140) => (s.length > n ? `${s.slice(0, n)}…` : s);

/** Human report: what changed, what is dead, and what to do about each. */
export function formatQuotes(r) {
  const lines = [`Quoted vendor strings · ${r.quotes} quotes on ${r.pages} pages · exit ${r.exitCode}`];
  lines.push(`found ${r.found.length} · not on their pages ${r.missing.length} · known unverifiable ${r.known.length} · unchecked (page failed) ${r.unchecked.length}`);
  if (r.failedUrls.length) {
    lines.push('', 'Cited pages that failed (fix the `@see` in models/*.yaml: find where the page moved via the vendor llms.txt or docs index; the quotes they back are unchecked):');
    for (const f of r.failedUrls) lines.push(`  ${f.error} · ${f.url}`);
  }
  if (r.missing.length) {
    lines.push('', 'Quotes no longer on their pages (the vendor changed the text: read the page, then fix the row, its price or bound, and the quote):');
    for (const m of r.missing) {
      lines.push(`  ${m.model ?? '(file header)'} · ${m.file}:${m.line}`);
      for (const f of m.absent) lines.push(`    missing: "${short(f)}"`);
      lines.push(`    pages: ${m.urls.join(' ')}`);
    }
  }
  if (r.stale.length) {
    lines.push('', 'Stale lines in the known-quotes file (remove them):');
    for (const s of r.stale) lines.push(`  ${s.model} | ${short(s.fragment)}  (${s.why})`);
  }
  if (r.unwatched.length) {
    lines.push('', `Prices nothing watches (${r.unwatched.length}): a new price here would go unnoticed. Quote the vendor's price beside an \`@see\`, or read its price page in providers/<provider>.mjs (\`prices\` on the source):`, ...r.unwatched.map((id) => `  ${id}`));
  }
  if (r.uncited.length) {
    const files = {};
    for (const name of r.uncited.map((q) => q.file.replace(/^.*\/|\.yaml$/g, ''))) files[name] = (files[name] ?? 0) + 1;
    const one = r.uncited.length === 1;
    lines.push('', `${r.uncited.length} quote${one ? '' : 's'} in ${one ? 'a comment block that cites' : 'comment blocks that cite'} no page, so nothing checks ${one ? 'it' : 'them'} (\`uncited\` in quotes.json): ${Object.entries(files).map(([file, n]) => `${file} ${n}`).join(', ')}`);
  }
  return lines.join('\n') + '\n';
}

// ─── CLI ─────────────────────────────────────────────────────────────────────

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const USAGE = 'usage: node scripts/model-drift/quotes.mjs [--provider a,b] [--json] [--known file]\n';
  let values;
  try {
    ({ values } = parseArgs({
      args: process.argv.slice(2),
      strict: true,
      allowPositionals: false,
      options: { provider: { type: 'string', multiple: true }, json: { type: 'boolean' }, known: { type: 'string' } },
    }));
  } catch (e) {
    process.stderr.write(`quotes: ${e.message}\n${USAGE}`);
    process.exit(2);
  }
  const only = values.provider?.flatMap((v) => v.split(',')).map((s) => s.trim()).filter(Boolean);
  try {
    const r = await checkQuotes({
      modelsDir: process.env.LITEGEN_MODELS_DIR ?? join(here, '..', '..', 'models'),
      definitions: await loadDefinitions(join(here, 'providers')),
      only,
      knownFile: values.known ?? join(here, 'quotes-known.txt'),
    });
    process.stdout.write(values.json ? JSON.stringify(r, null, 2) + '\n' : formatQuotes(r));
    process.exitCode = r.exitCode;
  } catch (e) {
    if (!e.usage) throw e;
    process.stderr.write(`quotes: ${e.message}\n${USAGE}`);
    process.exitCode = 2;
  }
}
