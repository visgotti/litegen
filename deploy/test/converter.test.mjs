// The 3D converter's page goes out with the site when the env file says so, and
// only then: neither its files nor a link to them otherwise.
// Runs the real deploy.js with fakes at its edges (helpers/fake-edge.cjs).
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(here, '..', '..');
// Inside the repo's gitignored .artifacts/, never the OS temp directory.
mkdirSync(join(REPO, '.artifacts'), { recursive: true });
const SANDBOX = mkdtempSync(join(REPO, '.artifacts', 'deploy-converter-'));
after(() => rmSync(SANDBOX, { recursive: true, force: true }));

const ENV = {
  DO_DROPLET_IP: 'host.invalid',
  DO_SSH_HOST_KEY: `SHA256:${createHash('sha256').update('the host key').digest('base64').replace(/=+$/, '')}`,
  CLOUDFLARE_API_TOKEN: 'fake', CLOUDFLARE_ACCOUNT_ID: 'fake',
};

let runs = 0;
/** Runs `deploy.js <target>` in a copy whose landing export holds a converter from an earlier deploy. */
function deploy(target, says) {
  const root = join(SANDBOX, `run-${runs += 1}`);
  for (const path of ['deploy.js', 'litegen-core/src/config/mod.rs']) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    cpSync(join(REPO, path), join(root, path));
  }
  cpSync(join(REPO, 'deploy'), join(root, 'deploy'), { recursive: true, filter: (p) => !p.includes('/deploy/test') });
  for (const dir of ['dashboard', 'apps/landing/out/3d-converter']) mkdirSync(join(root, dir), { recursive: true });
  writeFileSync(join(root, 'apps/landing/out/3d-converter/index.html'), 'from an earlier deploy');
  writeFileSync(join(root, '.env.deploy'), Object.entries({ ...ENV, ...(says === undefined ? {} : { LITEGEN_DEPLOY_CONVERTER: says }) }).map(([k, v]) => `${k}=${v}\n`).join(''));
  const log = join(root, 'edge.jsonl');
  const res = spawnSync(process.execPath, ['--require', join(here, 'helpers', 'fake-edge.cjs'), join(root, 'deploy.js'), target], {
    encoding: 'utf8', cwd: root, env: { PATH: process.env.PATH, HOME: root, __LITEGEN_REEXEC: '1', FAKE_EDGE_LOG: log },
  });
  const entries = existsSync(log) ? readFileSync(log, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l)) : [];
  const builds = entries.filter((e) => /^npm (?:--prefix \S+ )?run build$/.test(e.cmd));
  const page = join(root, 'apps/landing/out/3d-converter/index.html');
  return {
    res,
    entries,
    built: builds.map((e) => e.dir || e.cmd.split(' ')[2]),
    linked: builds.filter((e) => /landing/.test(`${e.dir}${e.cmd}`)).map((e) => e.env.NEXT_PUBLIC_CONVERTER),
    page: existsSync(page) ? readFileSync(page, 'utf8') : null,
  };
}

test('with LITEGEN_DEPLOY_CONVERTER=true, `web` builds the converter first and ships its page in the site, which links it', () => {
  const { res, built, linked, page, entries } = deploy('web', 'true');
  assert.equal(res.status, 0, res.stderr);
  // First: a computer without the tools for its WebAssembly says so in seconds.
  assert.deepEqual(built, ['packages/3d-converter/js', 'apps/3d-converter', 'sdks/typescript', 'dashboard', 'apps/landing']);
  // Each from its locked packages.
  const installed = entries.filter((e) => e.cmd === 'npm ci --no-audit --no-fund').map((e) => e.dir);
  for (const dir of ['packages/3d-converter/js', 'packages/3d-viewer', 'apps/3d-converter']) assert.ok(installed.includes(dir), dir);
  assert.deepEqual(linked, ['true']);
  assert.equal(page, 'the converter');
});

test('without it, `web` builds no converter, links none, and ships none that an earlier deploy left', () => {
  for (const says of [undefined, '', 'false']) {
    const { res, built, linked, page } = deploy('web', says);
    assert.equal(res.status, 0, res.stderr);
    assert.deepEqual(built, ['sdks/typescript', 'dashboard', 'apps/landing'], says);
    assert.deepEqual(linked, [undefined], says);
    assert.equal(page, null, says);
  }
});

test('Cloudflare Pages gets the site without the converter, and without a link to it', () => {
  const { res, built, linked, page } = deploy('landing', 'true');
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(built, ['apps/landing']);
  assert.deepEqual([linked, page], [[undefined], null]);
});

test('another word is refused before anything is built', () => {
  const { res, entries } = deploy('web', 'yes');
  assert.notEqual(res.status, 0);
  assert.match(res.stderr, /LITEGEN_DEPLOY_CONVERTER is true or false, not yes/);
  assert.deepEqual(entries, []);
});
