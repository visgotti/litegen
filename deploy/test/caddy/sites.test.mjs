// Both Caddyfiles, and what shared-host mode makes of them, in the Caddy that
// docker-compose.web.yml runs: what a visitor's browser gets for each address.
// It needs Docker, which is why it isn't among the tests beside this folder.
// Run: npm run test:caddy
import { after, before, test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import http from 'node:http';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const { renderSiteCaddyfile, resolveSharedConfig } = createRequire(import.meta.url)('../../shared-host.js');
const DEPLOY_DIR = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const source = (file) => readFileSync(join(DEPLOY_DIR, file), 'utf8');
const IMAGE = /^ *image: (caddy:\S+)$/m.exec(source('docker-compose.web.yml'))[1];
const SHARED = resolveSharedConfig({ LITEGEN_SHARED_STACK: 'example-stack' });

const page = (title) => `<!doctype html><title>${title}</title>${'<p>words</p>'.repeat(200)}`;
const SCRIPT = `export const words = "${'words '.repeat(400)}";`;
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==', 'base64');
const FILES = {
  'landing/en.html': page('Home'),
  'landing/es.html': page('Inicio'),
  'landing/en/reference.html': page('Reference'),
  'landing/en/opengraph-image': PNG,
  'landing/404.html': page('Page not found'),
  'landing/favicon.ico': PNG,
  'landing/logos/one.png': PNG,
  'landing/_next/static/chunks/main-abc123.js': SCRIPT,
  'landing/3d-converter/index.html': page('3D Converter'),
  'landing/3d-converter/assets/index-abc123.js': SCRIPT,
  'landing/3d-converter/assets/converter-abc123.wasm': '\0asm',
  'app/index.html': page('LiteGen Dashboard'),
  'app/favicon.svg': '<svg xmlns="http://www.w3.org/2000/svg"/>',
  'app/assets/index-abc123.js': SCRIPT,
};

// Each file on a port of its own, since both say the same addresses.
const SITES = {
  'the public host': { port: 8001, text: source('Caddyfile') },
  'the public host, shared': { port: 8002, text: renderSiteCaddyfile(source('Caddyfile'), SHARED) },
  'the private host': { port: 8003, text: source('Caddyfile.visgotti') },
};
const PUBLIC = ['the public host', 'the public host, shared'];
const DASHBOARDS = [...PUBLIC.map((site) => [site, 'app.litegen.ai']), ['the private host', 'litegen.visgotti.com']];
const HASHED = 'public, max-age=31536000, immutable';

const docker = (...args) => execFileSync('docker', args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] }).trim();
let dir, container, api;
const ports = {};

before(async () => {
  // Inside the repo's gitignored .artifacts/, never the OS temp directory.
  mkdirSync(resolve(DEPLOY_DIR, '..', '.artifacts'), { recursive: true });
  dir = mkdtempSync(resolve(DEPLOY_DIR, '..', '.artifacts', 'deploy-caddy-'));
  for (const [name, body] of Object.entries(FILES)) {
    mkdirSync(dirname(join(dir, name)), { recursive: true });
    writeFileSync(join(dir, name), body);
  }
  // litegen's place: it says which path it was asked for.
  api = http.createServer((req, res) => res.end(`litegen: ${req.url}`)).listen(0, '0.0.0.0');
  await new Promise((up) => api.on('listening', up));
  const caddyfile = Object.values(SITES).map(({ port, text }) => text
    .replace(/^(\S+) \{$/gm, `http://$1:${port} {`)
    .replace(/(?:litegen|example-stack-api):4000/g, `host.docker.internal:${api.address().port}`)).join('\n');
  writeFileSync(join(dir, 'Caddyfile'), caddyfile);
  const published = Object.values(SITES).flatMap(({ port }) => ['-p', `127.0.0.1::${port}`]);
  const mounts = ['/srv', SHARED.edgeSiteDir].flatMap((at) => ['-v', `${dir}:${at}:ro`]);
  container = docker('run', '-d', '--add-host', 'host.docker.internal:host-gateway', ...published, ...mounts, IMAGE,
    'caddy', 'run', '--config', '/srv/Caddyfile', '--adapter', 'caddyfile');
  for (const [name, { port }] of Object.entries(SITES)) ports[name] = Number(docker('port', container, String(port)).split(':').at(-1));
  for (let tries = 0; ; tries += 1) {
    try { await get('the public host', 'litegen.ai', '/en'); break; } catch (e) {
      if (tries === 50) throw new Error(`Caddy doesn't answer: ${docker('logs', container)}`, { cause: e });
      await new Promise((r) => setTimeout(r, 100));
    }
  }
});

after(() => {
  if (container) docker('rm', '-f', container);
  api?.close();
  if (dir) rmSync(dir, { recursive: true, force: true });
});

/** One request, its path sent as it is written. */
function get(site, host, path, headers = {}) {
  return new Promise((done, failed) => {
    http.get({ host: '127.0.0.1', port: ports[site], path, headers: { host, ...headers }, agent: false }, (res) => {
      const parts = [];
      res.on('data', (part) => parts.push(part));
      res.on('end', () => done({ status: res.statusCode, headers: res.headers, body: Buffer.concat(parts) }));
    }).on('error', failed);
  });
}
const titleOf = ({ body }) => /<title>(.*?)<\/title>/.exec(body)?.[1];

test('the site: each page at its address, and an address nobody has gets the 404 page', async () => {
  for (const site of PUBLIC) {
    const ask = (path) => get(site, 'litegen.ai', path);
    for (const [path, title] of [['/en', 'Home'], ['/es', 'Inicio'], ['/en/reference', 'Reference']]) {
      const got = await ask(path);
      assert.deepEqual([got.status, titleOf(got)], [200, title], `${site} ${path}`);
    }
    // A search engine that is told 200 keeps an endless number of copies of one page.
    for (const path of ['/nope', '/en/nope', '/_next/static/chunks/gone-abc122.js', '/logos', '/en/reference.htm']) {
      const got = await ask(path);
      assert.deepEqual([got.status, titleOf(got)], [404, 'Page not found'], `${site} ${path}`);
      // A browser that kept this answer would miss the file once it is there.
      assert.equal(got.headers['cache-control'], 'no-cache', `${site} ${path}`);
    }
  }
});

test('the site: the front page, a name without its language and a slash at the end lead to the page', async () => {
  for (const site of PUBLIC) {
    for (const [path, status, to] of [
      ['/', 302, '/en'],
      ['/reference', 302, '/en/reference'],
      ['/es/', 301, '/es'],
      ['/en/reference/', 301, '/en/reference'],
    ]) {
      const got = await get(site, 'litegen.ai', path);
      assert.deepEqual([got.status, got.headers.location], [status, to], `${site} ${path}`);
    }
    const www = await get(site, 'www.litegen.ai', '/en/reference?q=1');
    assert.deepEqual([www.status, www.headers.location], [301, 'https://litegen.ai/en/reference?q=1']);
  }
});

test('the site: a slash at the end leads to no other host', async () => {
  for (const path of ['//example.com/', '///example.com/', '/%5Cexample.com/', '/\\example.com/', '/%2F/example.com/', '/%09/example.com/', '/.//example.com/']) {
    const { headers } = await get('the public host', 'litegen.ai', path);
    // As a browser reads it.
    assert.equal(new URL(headers.location ?? '', 'https://litegen.ai/').host, 'litegen.ai', `${path} leads to ${headers.location}`);
  }
});

test('the site: a page is asked for again after a deploy, a file named by its content never', async () => {
  for (const site of PUBLIC) {
    const ask = (path, headers) => get(site, 'litegen.ai', path, headers);
    for (const [path, kept] of [
      ['/en', 'no-cache'], ['/en/reference', 'no-cache'], ['/favicon.ico', 'no-cache'], ['/3d-converter/', 'no-cache'],
      ['/_next/static/chunks/main-abc123.js', HASHED], ['/3d-converter/assets/index-abc123.js', HASHED],
      ['/logos/one.png', 'public, max-age=86400'],
    ]) {
      assert.equal((await ask(path)).headers['cache-control'], kept, `${site} ${path}`);
    }
    const { etag } = (await ask('/en')).headers;
    const again = await ask('/en', { 'if-none-match': etag });
    assert.deepEqual([again.status, again.body.length], [304, 0], site);
  }
});

test('the site: what a browser and a preview need to be told of an answer', async () => {
  for (const site of PUBLIC) {
    for (const path of ['/en', '/nope', '/_next/static/chunks/main-abc123.js']) {
      const { headers } = await get(site, 'litegen.ai', path);
      assert.equal(headers['strict-transport-security'], 'max-age=31536000', path);
      assert.equal(headers['x-content-type-options'], 'nosniff', path);
      assert.equal(headers['x-frame-options'], 'DENY', path);
    }
    // The share card has no extension to tell its type by.
    assert.equal((await get(site, 'litegen.ai', '/en/opengraph-image')).headers['content-type'], 'image/png', site);
    for (const encoding of ['zstd', 'gzip']) {
      const packed = await get(site, 'litegen.ai', '/en', { 'accept-encoding': encoding });
      assert.equal(packed.headers['content-encoding'], encoding, site);
    }
  }
});

test('the site: the 3D converter, where a deploy has put one, keeps the slash its files are found by', async () => {
  for (const site of PUBLIC) {
    const ask = (path) => get(site, 'litegen.ai', path);
    const bare = await ask('/3d-converter');
    assert.deepEqual([bare.status >= 300 && bare.status < 400, new URL(bare.headers.location, 'https://litegen.ai/').pathname], [true, '/3d-converter/'], site);
    const got = await ask('/3d-converter/');
    assert.deepEqual([got.status, titleOf(got)], [200, '3D Converter'], site);
    assert.equal((await ask('/3d-converter/assets/converter-abc123.wasm')).headers['content-type'], 'application/wasm', site);
    assert.equal((await ask('/3d-converter/assets/gone-abc122.js')).status, 404, site);
  }
});

test('the dashboard: every address of its own is its page, asked for again each time, and a gone file is no page', async () => {
  for (const [site, host] of DASHBOARDS) {
    const ask = (path, headers) => get(site, host, path, headers);
    for (const path of ['/', '/keys', '/keys/1', '/oauth/consent?request=1']) {
      const got = await ask(path);
      assert.deepEqual([got.status, titleOf(got)], [200, 'LiteGen Dashboard'], `${site} ${path}`);
      assert.equal(got.headers['cache-control'], 'no-cache', `${site} ${path}`);
      assert.match(got.headers['content-security-policy'], /script-src 'self';.* frame-ancestors 'none'$/);
      assert.deepEqual([got.headers['x-frame-options'], got.headers['x-content-type-options']], ['DENY', 'nosniff']);
      assert.equal(got.headers['strict-transport-security'], 'max-age=31536000');
    }
    const script = await ask('/assets/index-abc123.js', { 'accept-encoding': 'gzip' });
    assert.deepEqual([script.status, script.headers['cache-control'], script.headers['content-encoding']], [200, HASHED, 'gzip'], site);
    assert.equal(script.headers['x-content-type-options'], 'nosniff', site);
    const gone = await ask('/assets/index-abc122.js');
    assert.deepEqual([gone.status, titleOf(gone), gone.headers['cache-control']], [404, undefined, undefined], site);
  }
});

test('the dashboard: its API is litegen under /api, and MCP clients find the sign-in at the root', async () => {
  for (const [site, host] of DASHBOARDS) {
    const said = async (path) => (await get(site, host, path)).body.toString();
    assert.equal(await said('/api/v1/models?provider=fal'), 'litegen: /v1/models?provider=fal', site);
    assert.equal(await said('/.well-known/oauth-protected-resource/api/mcp'), 'litegen: /.well-known/oauth-protected-resource/api/mcp', site);
  }
});
