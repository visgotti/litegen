// The runner of CI's jobs: that it reads ci.yml whole, and runs a job's steps as GitHub's machine would.
// `node --test 'scripts/ci/*.test.mjs'`. Each test makes a small repository with a workflow of its own.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test, { after } from 'node:test';
import { fileURLToPath } from 'node:url';
import { readWorkflow } from './workflow.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const ROOT = join(here, '..', '..');
const SANDBOX = mkdtempSync(join(tmpdir(), 'litegen-run-job-'));
after(() => rmSync(SANDBOX, { recursive: true, force: true }));

test('ci.yml is read whole: every job that ci-ok waits for, each step with something to do', () => {
  const { jobs, env } = readWorkflow(join(ROOT, '.github/workflows/ci.yml'));
  assert.ok(jobs['ci-ok'].needs.length >= 14);
  for (const job of jobs['ci-ok'].needs) {
    assert.ok(jobs[job], job);
    if (jobs[job].uses) continue;
    assert.ok(jobs[job].steps.length > 1, job);
    for (const step of jobs[job].steps) assert.ok(step.uses || step.run, `${job}: ${JSON.stringify(step)}`);
  }
  assert.equal(env.NODE_VERSION, '26');
  assert.equal(jobs.dashboard.defaults.run['working-directory'], 'dashboard');
  assert.deepEqual(jobs['dashboard-e2e'].strategy.matrix.include[0], { suite: 'main', config: 'playwright.config.ts' });
  assert.deepEqual(jobs['sdk-python'].strategy.matrix.python, ['3.10', '3.14']);
  // A script comes with its own indentation, and its comments.
  const wait = jobs.core.steps.find((step) => step.name === 'Wait for the S3 server').run;
  assert.match(wait, /^for _ in \$\(seq 120\); do\n {2}\[\[ /);
  for (const job of ['core', 'converter']) assert.match(jobs[job].env.TIMING_TESTS, /^\w+( \w+){5,}$/);
});

test('what the reader of workflows does not know stops it, instead of being read wrong', () => {
  const file = join(SANDBOX, 'odd.yml');
  for (const odd of ['a: &anchor 1\n', 'a: {b: 1\n', '\ta: 1\n', 'a: "open\n', 'a: 1\n   b: 2\n']) {
    writeFileSync(file, odd);
    assert.throws(() => readWorkflow(file), /odd\.yml/, odd);
  }
});

/** A repository of its own with this workflow, the runner in it, and what each step wrote into `said`. */
function repository(label, workflow, files = {}) {
  const dir = join(SANDBOX, label);
  mkdirSync(join(dir, '.github/workflows'), { recursive: true });
  cpSync(here, join(dir, 'scripts/ci'), { recursive: true });
  writeFileSync(join(dir, '.github/workflows/ci.yml'), workflow);
  writeFileSync(join(dir, '.gitignore'), 'node_modules/\n');
  for (const [name, body] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, name)), { recursive: true });
    writeFileSync(join(dir, name), body);
  }
  execFileSync('git', ['init', '-q', dir]);
  const said = join(SANDBOX, `${label}.said`);
  writeFileSync(said, '');
  const run = (...args) => {
    const res = spawnSync(process.execPath, [join(dir, 'scripts/ci/run-job.mjs'), ...args], {
      encoding: 'utf8', env: { PATH: process.env.PATH, HOME: process.env.HOME, TMPDIR: join(SANDBOX, `${label}-tmp`), SAID: said, OPENAI_API_KEY: 'sk-of-the-person' },
    });
    return { ...res, said: readFileSync(said, 'utf8') };
  };
  mkdirSync(join(SANDBOX, `${label}-tmp`), { recursive: true });
  return { dir, run };
}

test("a job's steps run in order, on a clean copy, with the workflow's settings and what steps hand on", () => {
  const { dir, run } = repository('order', `name: CI
env:
  GREETING: hello
jobs:
  build:
    name: build it
    runs-on: ubuntu-latest
    defaults:
      run:
        working-directory: app
    env:
      WHO: \${{ env.GREETING }} you
    steps:
      - uses: actions/checkout@v7
      - name: First
        run: |
          echo "$WHO in $(basename "$PWD"), $(cat new.txt), key '\${OPENAI_API_KEY:-}', $(ls ../node_modules 2>/dev/null)" >> /SAID
          echo "HANDED=on" >> "$GITHUB_ENV"
          mkdir -p "$RUNNER_TEMP/bin" && printf '#!/bin/sh\\necho mine' > "$RUNNER_TEMP/bin/tool" && chmod +x "$RUNNER_TEMP/bin/tool"
          echo "$RUNNER_TEMP/bin" >> "$GITHUB_PATH"
      - run: echo "$HANDED $(tool) $(git status --porcelain | wc -l | tr -d ' ')" >> /SAID && echo changed > new.txt
      - name: Elsewhere
        working-directory: other
        env:
          LAST: "a # b"
        run: basename "$PWD" >> /SAID && echo "$LAST" >> /SAID
`.replaceAll('/SAID', '"$SAID"'), { 'app/new.txt': 'not in git yet', 'other/x': '', 'node_modules/left-over': '' });
  const res = run('build', '--env', `SAID=${join(SANDBOX, 'order.said')}`);
  assert.equal(res.status, 0, res.stdout + res.stderr);
  assert.equal(res.said, "hello you in app, not in git yet, key '', \non mine 0\nother\na # b\n");
  assert.equal(readFileSync(join(dir, 'app/new.txt'), 'utf8'), 'not in git yet');
  assert.match(res.stdout, /First/);
});

test('a failed step ends the job, but for the steps that run then, and its last words are shown', () => {
  const { run } = repository('fails', `jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - run: true
      - name: Breaks
        run: echo it broke here | tee x; false | cat
      - name: Never
        run: echo never >> "$SAID"
      - name: Unless cancelled
        if: \${{ !cancelled() }}
        run: echo still >> "$SAID"
      - name: On failure
        if: \${{ failure() }}
        run: echo failed >> "$SAID"
`);
  const res = run('test', '--env', `SAID=${join(SANDBOX, 'fails.said')}`);
  assert.notEqual(res.status, 0);
  assert.equal(res.said, 'still\nfailed\n');
  assert.match(res.stdout, /it broke here/);
});

test("what is only for GitHub's machine is left out and named: root's commands, and Linux programs elsewhere", () => {
  const { run } = repository('runner-only', `jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - name: Room on the runner
        run: sudo rm -rf /usr/local/lib/android
      - name: Browser
        run: echo npx playwright install --with-deps chromium >> "$SAID"
      - run: echo done >> "$SAID"
`);
  const res = run('test', '--env', `SAID=${join(SANDBOX, 'runner-only.said')}`);
  assert.equal(res.status, 0, res.stdout);
  assert.equal(res.said, 'npx playwright install chromium\ndone\n');
  assert.match(res.stdout, /left out +Room on the runner/);
});

test("a job's databases are the ones services.sh started, never what listens on that port here", () => {
  const { run } = repository('databases', `jobs:
  test:
    runs-on: ubuntu-latest
    services:
      postgres:
        image: postgres:16-alpine
        ports: ['5432:5432']
      s3:
        image: zenko/cloudserver
        ports: ['9000:8000']
    env:
      LITEGEN_PG_TEST_URL: postgres://postgres:pw@127.0.0.1:5432/litegen_test
      LITEGEN_S3_TEST_ENDPOINT: http://127.0.0.1:9000
      LITEGEN_S3_TEST_KEY: accessKey1
      OWN: http://127.0.0.1:4000
    steps:
      - name: Tests
        run: echo "tests on '\${LITEGEN_PG_TEST_URL:-}' '\${LITEGEN_S3_TEST_ENDPOINT:-}' $OWN" >> "$SAID"
      - name: The same, on Postgres
        env:
          LITEGEN_DATABASE_URL: postgres://postgres:pw@127.0.0.1:5432/litegen_test
        run: echo "server on $LITEGEN_DATABASE_URL" >> "$SAID"
`);
  const env = ['--env', `SAID=${join(SANDBOX, 'databases.said')}`];
  const without = run('test', ...env);
  assert.equal(without.status, 0, without.stdout);
  assert.equal(without.said, "tests on '' '' http://127.0.0.1:4000\n");
  assert.match(without.stdout, /left out +The same, on Postgres .*services\.sh up/);
  mkdirSync(join(SANDBOX, 'databases-tmp', 'litegen-ci'), { recursive: true });
  writeFileSync(join(SANDBOX, 'databases-tmp', 'litegen-ci', 'services.env'), 'export LITEGEN_PG_TEST_URL=…\n');
  assert.equal(run('test', ...env).said, `${without.said}tests on 'postgres://postgres:pw@127.0.0.1:55432/litegen_test' 'http://127.0.0.1:59000' http://127.0.0.1:4000\nserver on postgres://postgres:pw@127.0.0.1:55432/litegen_test\n`);
});

test("services.sh starts what the jobs' own services are: the same images, each on CI's port with a 5 before it", () => {
  const { jobs } = readWorkflow(join(ROOT, '.github/workflows/ci.yml'));
  const started = readFileSync(join(here, 'services.sh'), 'utf8');
  const named = Object.values(jobs).flatMap((job) => Object.values(job.services ?? {}));
  assert.ok(named.length >= 4);
  for (const { image, ports } of named) {
    assert.ok(started.split('\n').some((line) => line.startsWith('    docker run') && line.includes(` ${image.split('@')[0].replace(/:latest$/, '')}`) && line.includes(`127.0.0.1:5${ports[0]}`)), `${image} ${ports[0]}`);
  }
});

test('a matrix runs each of its cases, or the one that is asked for; a job hands files to the next', () => {
  const { run } = repository('matrix', `jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - run: echo program > made
      - uses: actions/upload-artifact@v7
        with:
          name: the-program
          path: made
          if-no-files-found: error
  each:
    needs: build
    strategy:
      matrix:
        include:
          - suite: one
          - suite: two
    runs-on: ubuntu-latest
    steps:
      - uses: actions/download-artifact@v8
        with:
          name: the-program
          path: \${{ runner.temp }}/in
      - run: echo "$(cat "$RUNNER_TEMP/in/made") \${{ matrix.suite }}" >> "$SAID"
      - name: The second alone
        if: \${{ matrix.suite == 'two' }}
        run: echo alone >> "$SAID"
`);
  const env = ['--env', `SAID=${join(SANDBOX, 'matrix.said')}`];
  const early = run('each', ...env);
  assert.notEqual(early.status, 0);
  assert.match(early.stdout + early.stderr, /npm run ci -- build/);
  assert.equal(run('build', ...env).status, 0);
  assert.equal(run('each', ...env).said, 'program one\nprogram two\nalone\n');
  assert.equal(run('each', '--matrix', 'suite=one', ...env).said, 'program one\nprogram two\nalone\nprogram one\n');
});

test('without a job, or with one that is not there, it lists them', () => {
  const { run } = repository('lists', 'jobs:\n  lint:\n    name: the linter\n    runs-on: ubuntu-latest\n    steps:\n      - run: true\n');
  for (const args of [[], ['nope']]) {
    const res = run(...args);
    assert.notEqual(res.status, 0);
    assert.match(res.stdout + res.stderr, /lint +the linter/);
  }
});

test('npm run check runs the Node jobs side by side and says how each went', () => {
  const job = (name, run) => `  ${name}:\n    runs-on: ubuntu-latest\n    steps:\n      - run: ${run}\n      - name: Chromium\n        run: echo browser >> "$SAID"\n`;
  const { dir } = repository('check', `jobs:\n${job('scripts', 'echo scripts >> "$SAID"')}${job('sdk-typescript', 'echo sdk >> "$SAID"')}${job('viewer', 'echo viewer; exit 3')}${job('landing', 'true')}${job('dashboard', 'echo dashboard >> "$SAID"')}`);
  const said = join(SANDBOX, 'check.said');
  const res = spawnSync(process.execPath, [join(dir, 'scripts/ci/check.mjs'), '--env', `SAID=${said}`], { encoding: 'utf8', env: { PATH: process.env.PATH, HOME: process.env.HOME, TMPDIR: join(SANDBOX, 'check-tmp') } });
  assert.notEqual(res.status, 0);
  assert.deepEqual(readFileSync(said, 'utf8').trim().split('\n').filter((line) => line !== 'browser').sort(), ['dashboard', 'scripts', 'sdk']);
  // The dashboard's stories and the website's pages need a browser: CI has one, this leaves them out.
  assert.equal(readFileSync(said, 'utf8').match(/browser/g).length, 2);
  assert.match(res.stdout, /ok +dashboard/);
  assert.match(res.stdout, /FAILED +viewer/);
  assert.equal(existsSync(join(SANDBOX, 'check-tmp', 'litegen-ci', 'dashboard')), false);
});

test("npm run check -- --rust also looks at the layout, and runs the lint and the tests of the server and of the 3D library, by ci.yml's names of the steps", () => {
  const { jobs } = readWorkflow(join(ROOT, '.github/workflows/ci.yml'));
  const nothing = (name) => `  ${name}:\n    runs-on: ubuntu-latest\n    steps:\n      - run: true\n      - name: Chromium\n        run: exit 1\n`;
  // The steps of the job as they are called, each of which only says so.
  const said = (name) => `  ${name}:\n    runs-on: ubuntu-latest\n    steps:\n${jobs[name].steps.filter((step) => step.name).map(({ name: title }) => `      - name: ${JSON.stringify(title)}\n        run: |\n          printf '%s\\n' ${JSON.stringify(`${name}: ${title}`)} >> "$SAID"\n`).join('')}`;
  const { dir } = repository('check-rust', `jobs:\n${['landing', 'dashboard'].map(nothing).join('')}${['scripts', 'sdk-typescript', 'viewer'].map((name) => nothing(name).replace('exit 1', 'true')).join('')}${['core', 'converter'].map(said).join('')}`);
  execFileSync('git', ['-c', 'user.name=ci', '-c', 'user.email=ci@localhost', 'commit', '-q', '--allow-empty', '-m', 'the tree'], { cwd: dir });
  const file = join(SANDBOX, 'check-rust.said');
  const res = spawnSync(process.execPath, [join(dir, 'scripts/ci/check.mjs'), '--rust', '--env', `SAID=${file}`], { encoding: 'utf8', env: { PATH: process.env.PATH, HOME: process.env.HOME, TMPDIR: join(SANDBOX, 'check-rust-tmp') } });
  assert.equal(res.status, 0, res.stdout + res.stderr);
  assert.deepEqual(readFileSync(file, 'utf8').trim().split('\n'), [
    'core: Layout',
    'core: Clippy',
    'core: Tests (lib, integration suites, examples)',
    'core: The timing tests, alone',
    'converter: Layout',
    'converter: Clippy (the 3D library and the core)',
    "converter: The 3D library's tests, and the core's",
    'converter: The timing tests, alone',
  ]);
});

test('a step that is asked for by a name no step begins with is refused: a job with nothing to do would have passed', () => {
  const { run } = repository('no-such-step', 'jobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - name: Lint\n        run: true\n      - run: echo tests\n');
  for (const [asked, unknown] of [[['--steps', 'Lint,Test'], 'Test'], [['--until', 'Browser'], 'Browser']]) {
    const res = run('test', ...asked);
    assert.notEqual(res.status, 0, res.stdout);
    assert.match(res.stderr, new RegExp(`no step that begins with "${unknown}".*Lint, echo tests`), res.stdout);
  }
  assert.equal(run('test', '--steps', 'Lint,echo').status, 0);
});

test('services.sh names what the tests need, and refuses a word it does not know', () => {
  const docker = join(SANDBOX, 'bin', 'docker');
  mkdirSync(dirname(docker), { recursive: true });
  writeFileSync(docker, `#!/bin/sh\necho "$@" >> "${SANDBOX}/docker.said"\n`);
  chmodSync(docker, 0o755);
  const env = { PATH: `${dirname(docker)}:${process.env.PATH}`, TMPDIR: SANDBOX, HOME: process.env.HOME, WAIT: '0' };
  const services = (...args) => spawnSync('bash', [join(here, 'services.sh'), ...args], { encoding: 'utf8', env });
  const up = services('up');
  assert.equal(up.status, 0, up.stderr);
  for (const name of ['LITEGEN_PG_TEST_URL', 'LITEGEN_REDIS_TEST_URL', 'LITEGEN_S3_TEST_ENDPOINT', 'LITEGEN_S3_TEST_KEY', 'LITEGEN_S3_TEST_SECRET']) assert.match(up.stdout, new RegExp(`^export ${name}=`, 'm'));
  const down = services('down');
  assert.equal(down.status, 0, down.stderr);
  assert.match(readFileSync(join(SANDBOX, 'docker.said'), 'utf8'), /rm -fv litegen-test-pg litegen-test-redis litegen-test-s3/);
  assert.notEqual(services('sideways').status, 0);
});
