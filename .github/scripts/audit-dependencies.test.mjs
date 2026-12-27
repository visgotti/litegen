// audit-dependencies.mjs in a throwaway repository, with stand-ins for npm and
// cargo-audit that answer in their real shapes.
// Run: node --test .github/scripts/audit-dependencies.test.mjs
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT = join(dirname(fileURLToPath(import.meta.url)), 'audit-dependencies.mjs');
const SANDBOX = mkdtempSync(join(tmpdir(), 'audit-dependencies-'));
after(() => rmSync(SANDBOX, { recursive: true, force: true }));

const npmAnswer = (...found) => ({
  vulnerabilities: Object.fromEntries(found.flatMap(([id, name, severity]) => [
    [name, { name, severity, via: [{ name, title: `${name} is broken`, url: `https://github.com/advisories/${id}`, severity, range: '<2.0.0' }] }],
    // A package that is only in the list for what it depends on names it, and no advisory of its own.
    [`uses-${name}`, { name: `uses-${name}`, severity, via: [name] }],
  ])),
  metadata: { vulnerabilities: { total: found.length * 2 } },
});
const cargoAnswer = (...found) => ({
  vulnerabilities: { list: found.map(([id, name]) => ({ advisory: { id, title: `${name} is broken` }, package: { name, version: '1.0.0' }, versions: { patched: ['>=2.0.0'] } })) },
  warnings: { unmaintained: [{ advisory: { id: 'RUSTSEC-2026-0001' }, package: { name: 'tired', version: '0.1.0' } }] },
});

/** `shipped` and `all`: npm's answer without and with development tools. `cargo`: cargo-audit's. */
function audit({ shipped = npmAnswer(), all = shipped, cargo = cargoAnswer(), accepted = [], locks = ['web/package-lock.json', 'core/Cargo.lock'], deleted = [] } = {}) {
  const root = mkdtempSync(join(SANDBOX, 'repo-'));
  const file = (path, body) => { mkdirSync(dirname(join(root, path)), { recursive: true }); writeFileSync(join(root, path), body); };
  for (const lock of locks) file(lock, '');
  file('.github/audit-accepted.json', JSON.stringify({ accepted }));
  execFileSync('git', ['init', '-q'], { cwd: root });
  execFileSync('git', ['add', '.'], { cwd: root });
  for (const lock of deleted) rmSync(dirname(join(root, lock)), { recursive: true });
  // Not in git: another checkout's, or a dependency's own.
  file('web/node_modules/x/package-lock.json', '');
  const answers = join(root, 'answers');
  mkdirSync(answers);
  const say = (name, answer) => writeFileSync(join(answers, name), typeof answer === 'string' ? answer : JSON.stringify(answer));
  say('shipped', shipped); say('all', all); say('cargo', cargo);
  const bin = join(root, 'bin');
  mkdirSync(bin);
  // Both exit 1 when they find something, and npm when it can't ask.
  const standIn = (name, body) => { writeFileSync(join(bin, name), `#!/bin/sh\n${body}\nexit 1\n`); chmodSync(join(bin, name), 0o755); };
  standIn('npm', `echo "npm $* in $(basename "$PWD")" >> "${root}/ran"; case "$*" in *--omit=dev*) cat "${answers}/shipped";; *) cat "${answers}/all";; esac`);
  standIn('cargo-audit', `echo "cargo-audit $*" >> "${root}/ran"; cat "${answers}/cargo"`);
  const res = spawnSync(process.execPath, [SCRIPT], { cwd: root, encoding: 'utf8', env: { PATH: `${bin}:${process.env.PATH}` } });
  return { status: res.status, out: res.stdout + res.stderr };
}

const HIGH = ['GHSA-aaaa-bbbb-cccc', 'parser', 'high'];
const RUST = ['RUSTSEC-2026-0999', 'codec'];

test('nothing known passes, and names every lock it asked about', () => {
  const { status, out } = audit();
  assert.equal(status, 0, out);
  for (const lock of ['web/package-lock.json', 'core/Cargo.lock']) assert.match(out, new RegExp(`${lock}.*ok`));
  assert.equal(out.includes('node_modules'), false);
  // Named, not failed: nobody can fix that by raising a version.
  assert.match(out, /unmaintained.*tired/);
});

test('a high advisory in a package that ships fails, named with its lock, and once', () => {
  const { status, out } = audit({ shipped: npmAnswer(HIGH) });
  assert.equal(status, 1);
  assert.equal(out.split('GHSA-aaaa-bbbb-cccc').length - 1, 1, out);
  assert.match(out, /web\/package-lock\.json.*GHSA-aaaa-bbbb-cccc.*parser.*parser is broken/);
});

test('an advisory against a locked crate fails', () => {
  const { status, out } = audit({ cargo: cargoAnswer(RUST) });
  assert.equal(status, 1);
  assert.match(out, /core\/Cargo\.lock.*RUSTSEC-2026-0999.*codec 1\.0\.0.*>=2\.0\.0/);
});

test('a moderate one, and one in a development tool, are counted but pass', () => {
  const { status, out } = audit({ shipped: npmAnswer(['GHSA-1', 'a', 'moderate']), all: npmAnswer(['GHSA-1', 'a', 'moderate'], HIGH, ['GHSA-2', 'b', 'critical']) });
  assert.equal(status, 0, out);
  assert.match(out, /1 moderate/);
  assert.match(out, /development tools: 1 critical, 1 high/);
});

test('one in a development tool of the root lock fails: those tools deploy', () => {
  const { status, out } = audit({ shipped: npmAnswer(), all: npmAnswer(HIGH), locks: ['package-lock.json', 'web/package-lock.json', 'core/Cargo.lock'] });
  assert.equal(status, 1, out);
  assert.match(out, /^(?:FAIL |::error::)package-lock\.json: GHSA-aaaa-bbbb-cccc.*parser/m);
  assert.match(out, /^web\/package-lock\.json: ok \(in development tools: 1 high\)/m);
});

test('an accepted advisory passes in its own lock only, and its reason is shown', () => {
  const accepted = [{ lock: 'web/package-lock.json', id: 'GHSA-aaaa-bbbb-cccc', package: 'parser', reason: 'It reads one page we fetch.' }];
  const { status, out } = audit({ shipped: npmAnswer(HIGH), accepted });
  assert.equal(status, 0, out);
  assert.match(out, /accepted GHSA-aaaa-bbbb-cccc.*\n *because: It reads one page we fetch\./);
  const elsewhere = audit({ shipped: npmAnswer(HIGH), accepted, locks: ['web/package-lock.json', 'site/package-lock.json', 'core/Cargo.lock'] });
  assert.equal(elsewhere.status, 1);
  assert.match(elsewhere.out, /site\/package-lock\.json.*GHSA-aaaa-bbbb-cccc/);
});

test('an accepted advisory nothing reports any more fails, so the list holds only what is true', () => {
  const { status, out } = audit({ accepted: [{ lock: 'core/Cargo.lock', id: 'RUSTSEC-2020-0001', package: 'old', reason: 'Was needed once.' }] });
  assert.equal(status, 1);
  assert.match(out, /RUSTSEC-2020-0001.*take it off/);
});

test('an accepted advisory without a reason fails', () => {
  const { status, out } = audit({ shipped: npmAnswer(HIGH), accepted: [{ lock: 'web/package-lock.json', id: 'GHSA-aaaa-bbbb-cccc', package: 'parser', reason: ' ' }] });
  assert.equal(status, 1);
  assert.match(out, /GHSA-aaaa-bbbb-cccc.*reason/);
});

test('a lock that is deleted and not committed yet is not asked about', () => {
  const { status, out } = audit({ locks: ['web/package-lock.json', 'core/Cargo.lock', 'gone/package-lock.json'], deleted: ['gone/package-lock.json'] });
  assert.equal(status, 0, out);
  assert.doesNotMatch(out, /gone/);
});

test('no answer is not a pass', () => {
  // What npm prints when it can't reach the registry.
  const unreachable = { message: 'request to https://registry.npmjs.org/ failed', error: { summary: '', detail: '' } };
  for (const answers of [{ shipped: unreachable }, { shipped: '' }, { cargo: '' }, { cargo: '{}' }]) {
    const { status, out } = audit(answers);
    assert.equal(status, 1, JSON.stringify(answers));
    assert.match(out, /couldn't be checked/);
  }
});
