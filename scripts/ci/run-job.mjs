#!/usr/bin/env node
// run-job.mjs: runs a job of .github/workflows/ci.yml on this machine, its own steps, as GitHub would.
//
//   npm run ci                               the jobs there are
//   npm run ci -- dashboard                  one of them
//   npm run ci -- dashboard-e2e --matrix suite=access
//   npm run ci -- mcp --binary litegen-core/target/debug/litegen
//
// It works on a clean copy: what git tracks and what it would add, as it is now, and nothing else. So it
// finds a file you forgot, and leaves your node_modules and builds alone. A step runs in bash with the
// workflow's settings and none of your shell's own, so no test meets a vendor's key.
//
// What differs from GitHub's machine: the tools are yours (Node, Rust, Python, Docker), the databases a
// job has are those that `scripts/ci/services.sh up` started, never one of yours, and what can't be done
// here is left out and named: a command for root, the download of a Linux program on another system, or
// what needs a database while none is up.
//
//   --matrix <name>=<value>  only this case of a job's matrix
//   --binary <litegen>       this server for the jobs that take the one `release-binary` built
//   --until <step>           stop before this step
//   --steps <a,b>            only the steps whose names begin so
//   --here                   in the working tree itself, for a job that builds for long
//   --env <NAME>=<value>     one more setting for every step
//   --keep                   leave the copy there, to look at
import { execFileSync, spawnSync } from 'node:child_process';
import { appendFileSync, constants, copyFileSync, cpSync, existsSync, lstatSync, mkdirSync, readFileSync, readlinkSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, isAbsolute, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { readWorkflow } from './workflow.mjs';

const ROOT = fileURLToPath(new URL('../..', import.meta.url)).replace(/\/$/, '');
const WORK = join(tmpdir(), 'litegen-ci');
const ARTIFACTS = join(WORK, 'artifacts');

function options(argv) {
  const opt = { job: '', matrix: {}, env: {}, binary: '', until: '', steps: [], here: false, keep: false };
  const pair = (text = '') => { const i = text.indexOf('='); if (i < 1) quit(`"${text}" isn't <name>=<value>`); return [text.slice(0, i), text.slice(i + 1)]; };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--here') opt.here = true;
    else if (arg === '--keep') opt.keep = true;
    else if (arg === '--matrix' || arg === '--env') { const [name, value] = pair(argv[++i]); opt[arg.slice(2)][name] = value; }
    else if (arg === '--binary' || arg === '--until') opt[arg.slice(2)] = argv[++i] ?? quit(`${arg} needs a value`);
    else if (arg === '--steps') opt.steps = (argv[++i] ?? '').split(',').filter(Boolean);
    else if (arg.startsWith('-') || opt.job) quit(`unknown: ${arg}`);
    else opt.job = arg;
  }
  return opt;
}
function quit(why) { console.error(why); process.exit(2); }

/** Copies the working tree as a checkout would have it into `to`, with a commit of its own to compare against. */
function cleanCopy(to) {
  rmSync(to, { recursive: true, force: true });
  const files = execFileSync('git', ['ls-files', '-z', '--cached', '--others', '--exclude-standard'], { cwd: ROOT, encoding: 'utf8', maxBuffer: 1 << 28 }).split('\0').filter(Boolean);
  const made = new Set();
  for (const file of new Set(files)) {
    const from = join(ROOT, file);
    const stat = lstatSync(from, { throwIfNoEntry: false });
    if (!stat || stat.isDirectory()) continue; // deleted, and not committed yet
    const dir = dirname(join(to, file));
    if (!made.has(dir)) { mkdirSync(dir, { recursive: true }); made.add(dir); }
    if (stat.isSymbolicLink()) symlinkSync(readlinkSync(from), join(to, file));
    else copyFileSync(from, join(to, file), constants.COPYFILE_FICLONE);
  }
  const git = (...args) => execFileSync('git', ['-c', 'user.name=ci', '-c', 'user.email=ci@localhost', '-c', 'commit.gpgsign=false', '-c', 'core.hooksPath=/dev/null', ...args], { cwd: to, stdio: ['ignore', 'ignore', 'inherit'] });
  git('init', '-q');
  git('add', '-A');
  git('commit', '-qm', 'the tree as it is');
}

/** The cases of a job's matrix that are asked for: each a map of its values. */
function casesOf(job, wanted) {
  const { include = [], ...axes } = job.strategy?.matrix ?? {};
  let cases = Object.entries(axes).reduce((all, [name, values]) => all.flatMap((one) => values.map((value) => ({ ...one, [name]: value }))), [{}]);
  if (include.length) cases = include;
  for (const [name, value] of Object.entries(wanted)) {
    if (!cases.some((one) => one[name] === value)) quit(`this job has no ${name}=${value}, but ${cases.map((one) => one[name]).join(', ')}`);
    cases = cases.filter((one) => one[name] === value);
  }
  return cases;
}

/** What a step is called: its name, or the first line of what it does. */
const titleOf = (step) => step.name ?? (step.run ?? step.uses).split('\n')[0];

/** Why a step isn't for this machine, if it isn't. */
function onlyThere(step) {
  if (/\bsudo\b/.test(step.run)) return "it is root's work on GitHub's machine";
  if (process.platform !== 'linux' && /linux/.test(step.run) && /\bcurl\b/.test(step.run)) return 'it fetches a Linux program: have it on your PATH';
  if (process.platform !== 'linux' && /install-wasm-tools\.sh/.test(step.run)) return 'it fetches Linux programs: have wasm-bindgen and wasm-opt on your PATH (packages/3d-converter/README.md)';
  return '';
}

function runCase(workflow, name, job, values, opt) {
  const label = [name, ...Object.values(values)].join('-').replace(/[^\w.-]+/g, '_');
  const work = join(WORK, label);
  const checkout = opt.here ? ROOT : join(work, 'litegen');
  const temp = join(work, 'temp');
  const logs = join(work, 'logs');
  rmSync(work, { recursive: true, force: true });
  for (const dir of [temp, logs, ARTIFACTS]) mkdirSync(dir, { recursive: true });
  if (!opt.here) cleanCopy(checkout);

  let env = {
    HOME: process.env.HOME, USER: process.env.USER ?? '', TMPDIR: process.env.TMPDIR ?? '/tmp', PATH: process.env.PATH, LANG: 'en_US.UTF-8', TERM: 'dumb',
    CI: 'true', RUNNER_TEMP: temp, GITHUB_WORKSPACE: checkout, GITHUB_SHA: execFileSync('git', ['rev-parse', 'HEAD'], { cwd: checkout, encoding: 'utf8' }).trim(),
  };
  // Expressions: the few that ci.yml uses. Another stops the run, so that none goes on as an empty word.
  const value = (what) => {
    const [, from, key] = /^(matrix|env|runner|github)\.(\w+)$/.exec(what) ?? [];
    if (from === 'matrix' && key in values) return values[key];
    if (from === 'env') return env[key] ?? '';
    if (what === 'runner.temp') return temp;
    if (what === 'github.workspace') return checkout;
    if (what === 'github.event_name') return 'push';
    throw new Error(`scripts/ci/run-job.mjs doesn't know \${{ ${what} }}`);
  };
  const fill = (text) => String(text).replace(/\$\{\{ *([^}]+?) *\}\}/g, (_, what) => { const [, a, not, b] = /^([\w.]+) (!?)=+ '([^']*)'$/.exec(what) ?? []; return a ? String((value(a) === b) !== Boolean(not)) : value(what); });
  let failed = '';
  const holds = (condition = '') => {
    const what = condition.replace(/^\$\{\{ *| *\}\}$/g, '');
    if (!what) return !failed;
    if (what === 'always()' || what === '!cancelled()') return true;
    if (what === 'failure()') return Boolean(failed);
    return !failed && fill(`\${{ ${what} }}`) === 'true';
  };
  // The job's databases stand on this machine's ports in CI. Here something of yours may listen on those, so an
  // address of theirs is services.sh's: the same port with a 5 before it. While none is up it is null.
  const ports = new Set(Object.values(job.services ?? {}).flatMap((service) => service.ports ?? []).map((port) => port.split(':')[0]));
  const up = existsSync(join(WORK, 'services.env'));
  const settings = (given = {}) => Object.entries(given).map(([key, text]) => {
    let theirs = false;
    const here = fill(text).replace(/\b127\.0\.0\.1:(\d+)/g, (address, port) => { if (!ports.has(port)) return address; theirs = true; return `127.0.0.1:5${port}`; });
    return [key, theirs && !up ? null : here];
  });
  // Without its address a test that needs one skips itself, as with `cargo test` alone.
  for (const given of [workflow.env, job.env]) for (const [key, text] of settings(given)) if (text !== null) env[key] = text;
  if (ports.size && !up) console.log('  note      no database is up, so what needs one is skipped: scripts/ci/services.sh up');
  Object.assign(env, opt.env);

  const say = (how, step, more = '') => console.log(`  ${how.padEnd(9)} ${step}${more && `  (${more})`}`);
  const under = (path) => (isAbsolute(path) ? path : join(checkout, path));
  for (const [i, step] of job.steps.entries()) {
    const title = titleOf(step);
    if (opt.until && title.startsWith(opt.until)) break;
    if (opt.steps.length && !opt.steps.some((wanted) => title.startsWith(wanted))) continue;
    if (!holds(step.if)) continue;
    const given = Object.fromEntries(Object.entries(step.with ?? {}).map(([key, text]) => [key, fill(text)]));
    if (step.uses?.includes('/upload-artifact@')) {
      const to = join(ARTIFACTS, given.name);
      rmSync(to, { recursive: true, force: true });
      for (const path of given.path.split('\n').map((p) => p.trim()).filter(Boolean)) {
        if (existsSync(under(path))) cpSync(under(path), path.endsWith('/') ? to : join(to, basename(path)), { recursive: true });
        else if (given['if-no-files-found'] === 'error') failed ||= `${path} wasn't made`;
      }
      continue;
    }
    if (step.uses?.includes('/download-artifact@')) {
      if (given.name === 'litegen-release' && opt.binary) {
        mkdirSync(join(ARTIFACTS, given.name), { recursive: true });
        copyFileSync(resolve(opt.binary), join(ARTIFACTS, given.name, 'litegen'), constants.COPYFILE_FICLONE);
      }
      if (!existsSync(join(ARTIFACTS, given.name))) {
        const from = [job.needs].flat().filter(Boolean).join(' and ');
        failed = `it needs what another job makes. First: npm run ci -- ${from}${given.name === 'litegen-release' ? ', or name a server you have: --binary litegen-core/target/debug/litegen' : ''}`;
        break;
      }
      cpSync(join(ARTIFACTS, given.name), under(given.path), { recursive: true });
      continue;
    }
    if (step.uses?.includes('/setup-python@') && !opt.here) {
      // The runner's Python is its own; this one is made for the job, from yours.
      const made = spawnSync('python3', ['-m', 'venv', join(temp, 'python')], { encoding: 'utf8' });
      if (made.status === 0) env.PATH = `${join(temp, 'python', 'bin')}:${env.PATH}`;
      continue;
    }
    if (step.uses) continue; // a tool that is this machine's own
    const own = settings(step.env);
    const why = own.some(([, text]) => text === null) ? 'it needs a database: scripts/ci/services.sh up' : onlyThere(step);
    if (why) { say('left out', title, why); continue; }

    const stepEnv = { ...env, ...Object.fromEntries(own) };
    const file = (kind) => { const path = join(temp, `${kind}-${i}`); writeFileSync(path, ''); return path; };
    const handed = { GITHUB_ENV: file('env'), GITHUB_PATH: file('path'), GITHUB_OUTPUT: file('output'), GITHUB_STEP_SUMMARY: file('summary') };
    const script = join(temp, `step-${i}.sh`);
    writeFileSync(script, fill(step.run).replaceAll(' --with-deps', ''));
    const log = join(logs, `${String(i + 1).padStart(2, '0')}.log`);
    const began = Date.now();
    const done = spawnSync('bash', ['--noprofile', '--norc', '-eo', 'pipefail', script], {
      cwd: under(step['working-directory'] ?? job.defaults?.run?.['working-directory'] ?? '.'), env: { ...stepEnv, ...handed }, encoding: 'utf8', maxBuffer: 1 << 30,
    });
    const said = `${done.stdout ?? ''}${done.stderr ?? ''}${done.error ? done.error.message : ''}`;
    appendFileSync(log, `# ${title}\n${said}`);
    say(done.status === 0 ? 'ok' : 'FAILED', title, `${((Date.now() - began) / 1000).toFixed(0)} s`);
    if (done.status !== 0) {
      failed ||= title;
      console.log(`${said.trimEnd().split('\n').slice(-40).map((line) => `    ${line}`).join('\n')}\n    (all of it: ${log})`);
    }
    for (const line of readFileSync(handed.GITHUB_ENV, 'utf8').split('\n').filter(Boolean)) env[line.slice(0, line.indexOf('='))] = line.slice(line.indexOf('=') + 1);
    for (const dir of readFileSync(handed.GITHUB_PATH, 'utf8').split('\n').filter(Boolean)) env.PATH = `${dir}:${env.PATH}`;
  }
  if (!failed && !opt.keep) rmSync(work, { recursive: true, force: true });
  else if (!opt.here && !opt.keep) rmSync(checkout, { recursive: true, force: true });
  return failed;
}

const opt = options(process.argv.slice(2));
const at = join(ROOT, '.github/workflows');
let workflow = readWorkflow(join(at, 'ci.yml'));
const jobs = Object.entries(workflow.jobs).filter(([name]) => name !== 'ci-ok');
if (!workflow.jobs[opt.job]) {
  console.error(`${opt.job ? `There is no job ${opt.job}. ` : ''}The jobs of ci.yml, for npm run ci -- <job>:\n${jobs.map(([name, job]) => `  ${name.padEnd(16)} ${(job.name ?? job.uses ?? '').replace(/ *\(?\$\{\{.*?\}\}\)?/, '')}`).join('\n')}`);
  process.exit(2);
}
let wanted = [[opt.job, workflow.jobs[opt.job]]];
if (workflow.jobs[opt.job].uses) { // a workflow of its own
  workflow = readWorkflow(join(ROOT, workflow.jobs[opt.job].uses));
  wanted = Object.entries(workflow.jobs);
}
// With a name that no step has, nothing would run, and the job would have passed.
const titles = wanted.flatMap(([, job]) => job.steps.map(titleOf));
for (const asked of [...opt.steps, opt.until].filter(Boolean)) {
  if (!titles.some((title) => title.startsWith(asked))) quit(`${opt.job} has no step that begins with "${asked}": ${titles.join(', ')}`);
}
let red = false;
for (const [name, job] of wanted) {
  for (const values of casesOf(job, opt.matrix)) {
    const title = [name, ...Object.values(values)].join(' ');
    console.log(`${title}${opt.here ? '' : ', on a clean copy'}`);
    const failed = runCase(workflow, name, job, values, opt);
    if (failed) red = true;
    console.log(failed ? `${title}: FAILED: ${failed}` : `${title}: passed`);
  }
}
process.exit(red ? 1 : 0);
