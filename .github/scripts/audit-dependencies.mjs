#!/usr/bin/env node
// audit-dependencies.mjs: fails when something this repository locks has a known
// vulnerability. It reads every Cargo.lock and package-lock.json in git, so a new
// one is covered from its first commit, and installs nothing.
//
//   - A Cargo.lock: any advisory of the RustSec database (cargo-audit). Crates that
//     are only unmaintained or yanked are named.
//   - A package-lock.json: a high or critical advisory in a package that ships
//     (npm audit --omit=dev). Lower ones, and those in development tools, are counted.
//     The root one counts whole as what ships: its tools deploy, and are handed every
//     production secret.
//
// .github/audit-accepted.json lists the ones accepted for now, each for one lock and
// with its reason. An entry nothing reports any more fails too: take it off. So does
// an audit that gets no answer.
import { execFile, execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

const ROOT = execFileSync('git', ['rev-parse', '--show-toplevel'], { encoding: 'utf8' }).trim();
const LOCKS = execFileSync('git', ['ls-files', '*Cargo.lock', '*package-lock.json'], { cwd: ROOT, encoding: 'utf8' })
  .split('\n')
  // One that is deleted stays in git's list until that is committed.
  .filter((lock) => lock && existsSync(join(ROOT, lock)));
const { accepted } = JSON.parse(readFileSync(join(ROOT, '.github', 'audit-accepted.json'), 'utf8'));

/** A command's answer as JSON, or undefined. Both tools exit 1 when they find something. */
const ask = (command, args, cwd) => new Promise((resolve) => {
  execFile(command, args, { cwd, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 }, (_error, stdout, stderr) => {
    try { resolve(JSON.parse(stdout)); } catch { process.stderr.write(stderr); resolve(undefined); }
  });
});

const count = (list) => ['critical', 'high', 'moderate', 'low'].flatMap((level) => {
  const n = list.filter((a) => a.severity === level).length;
  return n ? [`${n} ${level}`] : [];
}).join(', ');

async function auditCargo(lock) {
  const answer = await ask('cargo-audit', ['audit', '--json', '--file', lock], ROOT);
  if (!answer?.vulnerabilities?.list) return undefined;
  const crate = (p) => `${p.name} ${p.version}`;
  const notes = Object.entries(answer.warnings ?? {}).filter(([, list]) => list.length).map(([kind, list]) => `${kind}: ${list.map((w) => crate(w.package)).join(', ')}`);
  return {
    found: answer.vulnerabilities.list.map((v) => ({ id: v.advisory.id, what: `${crate(v.package)}: ${v.advisory.title} (fixed in ${v.versions.patched.join(', ') || 'no version'})` })),
    notes,
  };
}

async function auditNpm(lock) {
  const audit = (...args) => ask('npm', ['audit', '--json', '--package-lock-only', ...args], join(ROOT, dirname(lock)));
  const everything = audit();
  const [shipped, all] = await Promise.all([lock === 'package-lock.json' ? everything : audit('--omit=dev'), everything]);
  if (!shipped?.metadata || !all?.metadata) return undefined;
  // A package is listed for its own advisories and for those of what it depends on.
  const advisories = (answer) => new Map(Object.values(answer.vulnerabilities).flatMap((v) => v.via).filter((a) => typeof a === 'object').map((a) => [a.url.split('/').pop(), a]));
  const ships = advisories(shipped);
  const serious = ([, a]) => ['high', 'critical'].includes(a.severity);
  const lower = count([...ships].filter((a) => !serious(a)).map(([, a]) => a));
  const tools = count([...advisories(all)].filter(([id]) => !ships.has(id)).map(([, a]) => a));
  return {
    found: [...ships].filter(serious).map(([id, a]) => ({ id, what: `${a.name} ${a.range}: ${a.title} (${a.severity})` })),
    notes: [...(lower ? [`lower ones that ship: ${lower}`] : []), ...(tools ? [`in development tools: ${tools}`] : [])],
  };
}

// Side by side, but for cargo-audit: each run updates the one copy of its database.
let cargo = Promise.resolve();
const audits = LOCKS.map((lock) => (lock.endsWith('Cargo.lock') ? (cargo = cargo.then(() => auditCargo(lock))) : auditNpm(lock)));

const problems = [];
const used = new Set();
for (const entry of accepted.filter((a) => !a.reason?.trim())) problems.push(`${entry.lock}: ${entry.id} is accepted without a reason`);
for (const [i, lock] of LOCKS.entries()) {
  const result = await audits[i];
  if (!result) {
    problems.push(`${lock} couldn't be checked: ${lock.endsWith('Cargo.lock') ? 'cargo-audit' : 'npm audit'} gave no answer`);
    continue;
  }
  let open = 0;
  const lines = [];
  for (const { id, what } of result.found) {
    const entry = accepted.find((a) => a.lock === lock && a.id === id);
    if (entry) { used.add(entry); lines.push(`  accepted ${id} ${what}\n    because: ${entry.reason}`); } else { open += 1; problems.push(`${lock}: ${id} ${what}`); }
  }
  console.log(`${lock}: ${open ? `${open} open` : 'ok'}${result.notes.length ? ` (${result.notes.join('; ')})` : ''}`);
  for (const line of lines) console.log(line);
}
for (const entry of accepted.filter((a) => a.reason?.trim() && !used.has(a))) problems.push(`${entry.lock}: nothing reports ${entry.id} any more: take it off .github/audit-accepted.json`);

if (problems.length) {
  console.error(`\n${problems.map((p) => `${process.env.GITHUB_ACTIONS ? '::error::' : 'FAIL '}${p}`).join('\n')}`);
  console.error('\nRaise the version (npm audit fix, cargo update -p <crate>), or accept it in .github/audit-accepted.json with the reason.');
  process.exit(1);
}
