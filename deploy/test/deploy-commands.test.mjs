// Runs the real deploy.js with fakes only at its external edges (see
// helpers/fake-edge.cjs) and asserts the exact remote commands it sends.
// Run: npm run test:deploy
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync,
} from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const { backupCommand, databaseBackupScript, nightlyBackupScript, ownSite, sitePublishScript, startScript, swapForABuildScript } = createRequire(import.meta.url)('../shared-host.js');

const here = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(here, '..', '..');
const FAKE_EDGE = join(here, 'helpers', 'fake-edge.cjs');
const SERVER_CONFIG = 'litegen-core/src/config/mod.rs';

// Inside the repo's gitignored .artifacts/, never the OS temp directory.
mkdirSync(join(REPO, '.artifacts'), { recursive: true });
const SANDBOX = mkdtempSync(join(REPO, '.artifacts', 'deploy-commands-'));
after(() => rmSync(SANDBOX, { recursive: true, force: true }));

const SHA = '0123456789abcdef0123456789abcdef01234567';
const IMAGE = `ghcr.io/example-owner/litegen:${SHA}`;
const LATEST = 'ghcr.io/example-owner/litegen:latest';
const HOST = 'host.invalid';
const NOW = Date.parse('2026-01-15T12:00:00.000Z');

/** A host key's fingerprint, as `ssh-keygen -l` prints it. */
const fingerprint = (key) => `SHA256:${createHash('sha256').update(key).digest('base64').replace(/=+$/, '')}`;

const BASE_ENV = {
  DO_API_KEY: 'fake-do-token',
  DO_DROPLET_IP: HOST,
  DO_SSH_HOST_KEY: fingerprint('the host key'),
  GHCR_USER: 'example-owner',
  GHCR_TOKEN: 'fake-ghcr-token',
  LITEGEN__MASTER_KEY: 'fake-master-key',
  LITEGEN__SECRETS_KEY: 'fake-secrets-key',
  LITEGEN__OBSERVABILITY__METRICS_TOKEN: 'fake-metrics-token',
  POSTGRES_PASSWORD: 'fake-db-password',
  PROXY_BUILD: 'ghcr',
  APP_URL: 'https://app.example.com',
  DROPLET_NAME: 'example-droplet',
  CF_PAGES_PROJECT: 'example-landing',
};

let runs = 0;

// Each run gets its own copy of the deploy files, so build output and env files
// never touch the working tree. A setting given as `undefined` isn't in the env file;
// `files` are others of the repository; `named` is an env file besides .env.deploy;
// `noFile` has none at all.
function deploy(args, { envFile = {}, named = false, scenario = {}, caddyfile = null, files = {}, shell = {}, argv = null, noFile = false } = {}) {
  runs += 1;
  const root = join(SANDBOX, `run-${runs}`);
  mkdirSync(join(root, 'dashboard'), { recursive: true });
  mkdirSync(join(root, 'apps', 'landing'), { recursive: true });
  cpSync(join(REPO, 'deploy.js'), join(root, 'deploy.js'));
  cpSync(join(REPO, 'deploy'), join(root, 'deploy'), { recursive: true, filter: (p) => !p.includes('/deploy/test') });
  // Where deploy.js finds the names litegen reads.
  mkdirSync(dirname(join(root, SERVER_CONFIG)), { recursive: true });
  cpSync(join(REPO, SERVER_CONFIG), join(root, SERVER_CONFIG));
  for (const [path, body] of Object.entries(files)) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), body);
  }

  if (caddyfile) writeFileSync(join(root, 'deploy', 'Caddyfile.example'), caddyfile);

  const name = named ? '.env.deploy.example' : '.env.deploy';
  const settings = { ...BASE_ENV, ...(caddyfile ? { LITEGEN_CADDYFILE: 'Caddyfile.example' } : {}), ...envFile };
  const body = Object.entries(settings).filter(([, v]) => v !== undefined).map(([k, v]) => `${k}=${v}`).join('\n');
  if (!noFile) writeFileSync(join(root, name), `${body}\n`);

  // A file that is put in another's place is another file.
  const inode = () => (existsSync(join(root, name)) ? statSync(join(root, name)).ino : 0);
  const before = inode();
  const log = join(root, 'edge.jsonl');
  const res = spawnSync(process.execPath, ['--require', FAKE_EDGE, join(root, 'deploy.js'), ...(argv ?? [...args, ...(named ? [`--deploy-env=${name}`] : [])])], {
    encoding: 'utf8',
    cwd: root,
    // A clean environment: no real credential can reach the run.
    env: {
      PATH: process.env.PATH,
      HOME: root,
      __LITEGEN_REEXEC: '1',
      FAKE_EDGE_LOG: log,
      FAKE_EDGE_SCENARIO: JSON.stringify(scenario),
      ...shell,
    },
  });
  const entries = existsSync(log)
    ? readFileSync(log, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l))
    : [];
  const sent = entries.filter((e) => e.type === 'exec');
  return {
    res,
    root,
    entries,
    remote: sent.map((e) => e.cmd),
    // What each remote file was written with.
    written: Object.fromEntries(sent.flatMap((e) => {
      const to = /^(?:umask 077; )?cat > (\S+)\.next && mv -f \1\.next \1$/.exec(e.cmd);
      return to ? [[to[1], e.stdin]] : [];
    })),
    stdin: Object.fromEntries(sent.filter((e) => e.stdin !== undefined).map((e) => [e.cmd, e.stdin])),
    puts: entries.filter((e) => e.type === 'put').map((e) => e.remote),
    local: entries.filter((e) => e.type === 'local').map((e) => e.cmd),
    envFile: () => readFileSync(join(root, name), 'utf8'),
    envFileWritten: () => inode() !== before,
    envFileMode: () => (statSync(join(root, name)).mode & 0o777).toString(8),
  };
}

const whichRuns = (dir, compose) => `cd ${dir} && ${compose} exec -T litegen /app/litegen --version`;
const saved = (path) => `cat > ${path}.next && mv -f ${path}.next ${path}`;
const savedSecret = (path) => `umask 077; ${saved(path)}`;
// Where the new version's files wait for the backup.
const waitingDir = (dir) => `mkdir -p ${dir} && rm -rf ${dir}/next && mkdir -m 700 ${dir}/next`;

const composeBody = readFileSync(join(REPO, 'deploy', 'docker-compose.prod.yml'), 'utf8');
const overlayBody = readFileSync(join(REPO, 'deploy', 'docker-compose.shared.yml'), 'utf8');

// Whether the server has a database already, asked before anything is built.
const VOLUMES = 'if command -v docker >/dev/null 2>&1; then docker volume ls -q; fi';
const ENSURE_DOCKER = `command -v docker >/dev/null 2>&1 || (curl -fsSL https://get.docker.com | sh)
       systemctl enable --now docker 2>/dev/null || true
       docker compose version >/dev/null 2>&1 || (apt-get update -qq && apt-get install -y -qq docker-compose-plugin)`;
const GHCR_LOGIN = 'docker login ghcr.io -u example-owner --password-stdin';

const SINGLE = 'docker compose --env-file .env -f docker-compose.prod.yml';
const SINGLE_STACK = { remoteDir: '/opt/litegen', project: 'litegen', compose: SINGLE };
// Named by the fake clock.
const DUMP = 'litegen-20260115T120000Z';
const LITEGEN_ENV = `LITEGEN__OBSERVABILITY__METRICS_REQUIRE_AUTH='true'
LITEGEN__OBSERVABILITY__JSON_LOGS='true'
RUST_LOG='info'
LITEGEN__MASTER_KEY='fake-master-key'
LITEGEN__SECRETS_KEY='fake-secrets-key'
LITEGEN__OBSERVABILITY__METRICS_TOKEN='fake-metrics-token'
`;

const SHARED_ENV = { LITEGEN_SHARED_STACK: 'example-stack', LITEGEN_CADDYFILE: 'Caddyfile' };
const COMPOSE = 'docker compose -p example-stack --env-file .env -f docker-compose.prod.yml -f docker-compose.shared.yml';
const SHARED_STACK = { remoteDir: '/opt/example-stack', project: 'example-stack', compose: COMPOSE };

const cleanup = (repo, last = '') => `(
repo='${repo}'
cutoff='2026-01-08T12:00:00.000Z'
containers=$(docker ps -aq) || exit 1
in_use=$(printf '%s\\n' "$containers" | xargs -r docker inspect --format '{{.Image}}') || exit 1
kept=$(cat /opt/*/backups/*.files/.env | sed -n 's/^LITEGEN_IMAGE=//p' | tr -d "'" | xargs -r -n 1 docker image inspect --format '{{.Id}}')
docker image ls --no-trunc --format '{{.ID}}' \${repo:+"$repo"} | sort -u |
  xargs -r docker image inspect --format '{{.Id}} {{.Created}}' |
  awk -v cutoff="$cutoff" '$2 < cutoff { print $1 }' |
  while read -r id; do
    printf '%s\\n' "$in_use" "$kept" | grep -qxF "$id" && continue
    docker image inspect --format '{{range .RepoTags}}{{println .}}{{end}}{{range .RepoDigests}}{{println .}}{{end}}' "$id" |
      awk -v repo="$repo" 'repo == "" || index($0, repo ":") == 1 || index($0, repo "@") == 1' |
      xargs -r docker image rm
  done
${last}) >/dev/null 2>&1 || true`;
const CLEANUP = cleanup('ghcr.io/example-owner/litegen');
const SINGLE_CLEANUP = cleanup('', 'docker image prune -f --filter "until=168h"\n');

const PUBLISH = `set -eu
cd /opt/sites/example-stack
rm -rf .staging .previous
mkdir -p .staging/app .staging/landing
tar -C .staging/app --strip-components=1 -xzf /opt/example-stack/litegen-dashboard-dist.tgz
tar -C .staging/landing --strip-components=1 -xzf /opt/example-stack/litegen-landing-dist.tgz
swap_in() {
  mkdir .previous
  for d in app landing; do
    if [ -d "$d" ]; then mv "$d" ".previous/$d"; fi
    mv ".staging/$d" "$d"
  done
  rm -rf .staging .previous
}
rm -f Caddyfile.prev
if [ -f Caddyfile ]; then cp -p Caddyfile Caddyfile.prev; fi
published=0
restore() {
  if [ "$published" = 1 ]; then return 0; fi
  if [ -f Caddyfile.prev ]; then mv -f Caddyfile.prev Caddyfile; else rm -rf Caddyfile app landing; fi
}
trap restore EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
if [ ! -f Caddyfile ]; then swap_in; fi
mv -f Caddyfile.next Caddyfile
docker exec edge-caddy-1 caddy validate --adapter caddyfile --config /etc/caddy/Caddyfile
docker exec edge-caddy-1 caddy reload --adapter caddyfile --config /etc/caddy/Caddyfile
published=1
if [ -d .staging ]; then swap_in; fi`;

function assertNoSingleHostResidue(remote, puts) {
  const all = [...remote, ...puts];
  assert.deepEqual(all.filter((c) => c.includes('/opt/litegen')), []);
  assert.deepEqual(all.filter((c) => c.includes('docker image prune') || c.includes('docker system prune')), []);
  assert.deepEqual(all.filter((c) => c.includes('docker-compose.web.yml')), []);
  assert.deepEqual(remote.filter((c) => c.includes('curl -sf http://127.0.0.1:4000')), []);
  assert.deepEqual(remote.filter((c) => /\b(4000|80|443):(4000|80|443)\b/.test(c)), []);
}

// ─── Single-host mode ────────────────────────────────────────────────────────

test('without the setting, `proxy` (ghcr) sends the exact single-host commands', () => {
  const { res, remote, puts, stdin, written } = deploy(['proxy']);
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(puts, []);
  assert.deepEqual(remote, [
    VOLUMES,
    ENSURE_DOCKER,
    GHCR_LOGIN,
    waitingDir('/opt/litegen'),
    saved('/opt/litegen/next/docker-compose.prod.yml'),
    savedSecret('/opt/litegen/next/.env'),
    savedSecret('/opt/litegen/next/litegen.env'),
    `cd /opt/litegen/next && ${SINGLE} pull`,
    saved('/opt/litegen/backup.sh'),
    // What these two do is in shared-host.test.mjs, which runs them.
    backupCommand(SINGLE_STACK, DUMP),
    startScript(SINGLE_STACK, ['docker-compose.prod.yml', '.env', 'litegen.env'], DUMP),
    'curl -sf http://127.0.0.1:4000/health/live',
    whichRuns('/opt/litegen', SINGLE),
    nightlyBackupScript(SINGLE_STACK, true),
    SINGLE_CLEANUP,
  ]);
  assert.equal(stdin[GHCR_LOGIN], 'fake-ghcr-token');
  assert.deepEqual(written, {
    '/opt/litegen/next/docker-compose.prod.yml': composeBody,
    '/opt/litegen/next/.env': `LITEGEN_IMAGE='${IMAGE}'\nPOSTGRES_PASSWORD='fake-db-password'\n`,
    '/opt/litegen/next/litegen.env': LITEGEN_ENV,
    '/opt/litegen/backup.sh': databaseBackupScript(SINGLE_STACK),
  });
});

test('without the setting, `web` sends the exact single-host commands', () => {
  const { res, remote, puts, written } = deploy(['web']);
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(puts, [
    '/opt/litegen/litegen-dashboard-dist.tgz',
    '/opt/litegen/litegen-landing-dist.tgz',
  ]);
  assert.deepEqual(remote, [
    'mkdir -p /opt/litegen /opt/litegen/site',
    saved('/opt/litegen/docker-compose.web.yml.next'),
    saved('/opt/litegen/site/Caddyfile.next'),
    // What it does is in shared-host.test.mjs, which runs it.
    sitePublishScript(ownSite('/opt/litegen'), {
      dashboardTgz: '/opt/litegen/litegen-dashboard-dist.tgz',
      landingTgz: '/opt/litegen/litegen-landing-dist.tgz',
    }),
    'cd /opt/litegen && docker compose --env-file .env -f docker-compose.prod.yml -f docker-compose.web.yml ps',
  ]);
  assert.deepEqual(written, {
    '/opt/litegen/docker-compose.web.yml.next': readFileSync(join(REPO, 'deploy', 'docker-compose.web.yml'), 'utf8'),
    '/opt/litegen/site/Caddyfile.next': readFileSync(join(REPO, 'deploy', 'Caddyfile'), 'utf8'),
  });
});

test('a deploy says which version the server runs now, and when that is not the one it sent', () => {
  const now = (version) => deploy(['proxy'], { scenario: { runs: version } }).res;
  const sent = now(`litegen 0.1.0 (${SHA.slice(0, 7)})`);
  assert.equal(sent.status, 0, sent.stderr);
  assert.match(sent.stdout, new RegExp(`runs litegen 0\\.1\\.0 \\(${SHA.slice(0, 7)}\\)`));
  assert.equal(sent.stderr, '');
  // The container that answers is still the old one.
  const old = now('litegen 0.1.0 (0a1b2c3)');
  assert.equal(old.status, 0, old.stderr);
  assert.match(old.stderr, new RegExp(`0a1b2c3.*${SHA.slice(0, 7)}`));
  // An image from before it could say so.
  assert.equal(now(undefined).status, 0);
});

test('LITEGEN_NIGHTLY_BACKUP=off leaves the nightly backup out, and stays on this side', () => {
  const { res, remote, written } = deploy(['proxy'], { envFile: { LITEGEN_NIGHTLY_BACKUP: 'off' } });
  assert.equal(res.status, 0, res.stderr);
  assert.equal(remote.includes(nightlyBackupScript(SINGLE_STACK, false)), true);
  assert.equal(remote.includes(nightlyBackupScript(SINGLE_STACK, true)), false);
  assert.equal(Object.values(written).some((body) => body.includes('NIGHTLY')), false);
  // A word it doesn't know could be meant either way.
  const unknown = deploy(['proxy'], { envFile: { LITEGEN_NIGHTLY_BACKUP: 'never' } });
  assert.notEqual(unknown.res.status, 0);
  assert.match(unknown.res.stderr, /LITEGEN_NIGHTLY_BACKUP/);
  assert.deepEqual(unknown.remote, []);
});

test('a backup that fails stops the deploy before the new version starts, with the files the server runs with as they were', () => {
  for (const [mode, dir, options] of [['single', '/opt/litegen', {}], ['shared', '/opt/example-stack', { envFile: SHARED_ENV, named: true }]]) {
    const { res, remote, written } = deploy(['proxy'], { ...options, scenario: { backupFails: true } });
    assert.equal(res.status, 1, mode);
    assert.match(res.stderr, /back up the database/, mode);
    assert.equal(remote.at(-1), backupCommand({ remoteDir: dir }, DUMP), mode);
    // The new ones wait in next/, where nothing starts them.
    assert.deepEqual(Object.keys(written).filter((path) => !path.startsWith(`${dir}/next/`)), [`${dir}/backup.sh`], mode);
  }
});

test('a remote command that never finished has failed: one that was killed, or whose connection closed', () => {
  // Half a dump is no backup, and the start that follows changes the database.
  const killed = deploy(['proxy'], { scenario: { unfinished: ' sh backup.sh ', killed: true } });
  assert.equal(killed.res.status, 1);
  assert.match(killed.res.stderr, /killed.*KILL.*back up the database/);
  assert.equal(killed.remote.at(-1), backupCommand({ remoteDir: '/opt/litegen' }, DUMP));
  // The script that swaps in the new site puts the old one back when it is cut off.
  const cut = deploy(['web'], { envFile: SHARED_ENV, named: true, scenario: { unfinished: '--strip-components=1' } });
  assert.equal(cut.res.status, 1);
  assert.match(cut.res.stderr, /connection.*closed/);
  assert.doesNotMatch(cut.res.stdout, /Site published/);
});

test("a file that can't be sent is named, with the space the server has left where it goes", () => {
  const full = '/dev/vda1        49G   49G     0 100% /';
  const space = `Filesystem      Size  Used Avail Use% Mounted on\n${full}`;
  for (const [target, envFile, file] of [['web', {}, 'litegen-dashboard-dist.tgz'], ['proxy', { PROXY_BUILD: 'ondroplet' }, 'ctx.tgz']]) {
    const { res, remote } = deploy([target], { envFile, scenario: { putFails: 'Failure', space } });
    assert.equal(res.status, 1, target);
    assert.match(res.stderr, new RegExp(`/opt/litegen/${file.replaceAll('.', '\\.')}.*Failure`), target);
    assert.equal(res.stderr.includes(full), true, target);
    assert.equal(remote.at(-1), 'df -h /opt/litegen', target);
  }
  // With the connection gone there is nobody to ask, and what went wrong is still said.
  const lost = deploy(['web'], { scenario: { putFails: 'No response from server' } });
  assert.equal(lost.res.status, 1);
  assert.match(lost.res.stderr, /litegen-dashboard-dist\.tgz.*No response from server/);
});

// ─── Which server ─────────────────────────

test("a named env file that doesn't say which droplet, address or site it is for is refused", () => {
  // litegen.ai's own are the defaults, for .env.deploy alone: a second instance that
  // left them out took over its droplet.
  const droplets = [{ id: 1, name: 'litegen-proxy', ip: 'production.invalid' }];
  for (const [target, missing] of [['provision', 'DROPLET_NAME'], ['web', 'APP_URL'], ['web', 'LITEGEN_CADDYFILE'], ['landing', 'CF_PAGES_PROJECT']]) {
    const { res, entries, envFile } = deploy([target], {
      named: true,
      envFile: { LITEGEN_CADDYFILE: 'Caddyfile', CLOUDFLARE_API_TOKEN: 'fake', CLOUDFLARE_ACCOUNT_ID: 'fake', [missing]: undefined },
      scenario: { droplets },
    });
    assert.equal(res.status, 1, `${target} without ${missing}`);
    assert.match(res.stderr, new RegExp(`${missing}.*\\.env\\.deploy\\.example`), `${target} without ${missing}`);
    assert.deepEqual(entries, [], `${target} without ${missing}`);
    assert.equal(envFile().includes('production.invalid'), false);
  }
  // The template names each, so a copy asks for them.
  const template = readFileSync(join(REPO, '.env.deploy.template'), 'utf8');
  for (const name of ['DROPLET_NAME', 'APP_URL', 'LITEGEN_CADDYFILE', 'CF_PAGES_PROJECT']) {
    assert.match(template, new RegExp(`^${name}=$`, 'm'), name);
  }
});

test("a server that shows another host key than the saved one gets nothing", () => {
  for (const target of ['proxy', 'web']) {
    const { res, entries, local } = deploy([target], { scenario: { hostKey: 'somebody else' } });
    assert.equal(res.status, 1, target);
    assert.match(res.stderr, /another SSH host key/, target);
    assert.match(res.stderr, new RegExp(fingerprint('somebody else').replace(/[+/]/g, '\\$&')), target);
    assert.deepEqual(entries.filter((e) => ['connect', 'exec', 'put'].includes(e.type)), [], target);
    // Known before a build that takes a quarter of an hour.
    if (target === 'proxy') assert.equal(local.some((c) => c.includes('docker')), false);
  }
});

test('a server whose host key was never saved is refused, with the key it shows and how to check it', () => {
  const { res, entries } = deploy(['proxy'], { envFile: { DO_SSH_HOST_KEY: undefined } });
  assert.equal(res.status, 1);
  assert.match(res.stderr, /host key .* isn't saved/);
  assert.equal(res.stderr.includes(`DO_SSH_HOST_KEY=${fingerprint('the host key')}`), true);
  assert.match(res.stderr, /ssh-keygen -lf/);
  assert.deepEqual(entries.filter((e) => ['connect', 'exec', 'put'].includes(e.type)), []);
});

test('every connection checks the host key, and any of several saved ones will do', () => {
  const { res, entries } = deploy(['proxy'], { envFile: { DO_SSH_HOST_KEY: `${fingerprint('the RSA one')}, ${fingerprint('the host key')}` } });
  assert.equal(res.status, 0, res.stderr);
  const connects = entries.filter((e) => e.type === 'connect');
  assert.equal(connects.length > 0 && connects.every((e) => e.verified), true);
});

test('a dry run of `provision` asks nobody for the droplet, and says that one that is there is used again', () => {
  const { res, entries } = deploy(['provision', '--dry-run'], { envFile: { DO_DROPLET_IP: '' }, files: { '.ssh/id_ed25519.pub': 'ssh-ed25519 AAAA me' }, scenario: { droplets: [{ id: 1, name: 'example-droplet', ip: '192.0.2.1' }] } });
  assert.equal(res.status, 0, res.stderr);
  assert.match(res.stdout, /would look for the droplet example-droplet first, and use it again if it is there/);
  assert.deepEqual(entries, [], 'nobody was asked');
});

test('`provision` saves the host key of a droplet it has just made, and only then', () => {
  const made = deploy(['provision'], { envFile: { DO_SSH_HOST_KEY: undefined, DO_DROPLET_IP: '' }, files: { '.ssh/id_ed25519.pub': 'ssh-ed25519 AAAA me' }, scenario: { droplets: [] } });
  assert.equal(made.res.status, 0, made.res.stderr);
  assert.match(made.envFile(), /^DO_DROPLET_IP=new\.invalid$/m);
  assert.equal(made.envFile().includes(`\nDO_SSH_HOST_KEY=${fingerprint('the host key')}\n`), true);
  assert.equal(made.envFileMode(), '600');

  const found = deploy(['provision'], {
    envFile: { DO_SSH_HOST_KEY: undefined },
    scenario: { droplets: [{ id: 1, name: 'example-droplet', ip: 'found.invalid' }] },
  });
  assert.equal(found.res.status, 0, found.res.stderr);
  assert.match(found.envFile(), /^DO_DROPLET_IP=found\.invalid$/m);
  assert.equal(found.envFile().includes('DO_SSH_HOST_KEY'), false);
});

test("an argument deploy.js doesn't know stops it: a mistyped flag must not deploy for real", () => {
  for (const argv of [['proxy', '--dryrun'], ['proxy', '--deploy_env=.env.deploy.staging'], ['proxy', 'web'], ['proxy', '--deploy-env'], ['prox']]) {
    const { res, entries } = deploy([], { argv });
    assert.equal(res.status, 2, argv.join(' '));
    assert.equal(res.stderr.includes(argv.at(-1).split('=')[0]), true, argv.join(' '));
    assert.deepEqual(entries, [], argv.join(' '));
  }
});

test('`--deploy-env <file>` names the file as `--deploy-env=<file>` does', () => {
  const { res, remote } = deploy([], { argv: ['proxy', '--deploy-env', '.env.deploy.example'], named: true, envFile: SHARED_ENV });
  assert.equal(res.status, 0, res.stderr);
  assert.equal(remote.includes(waitingDir('/opt/example-stack')), true);
});

test('a named env file that does not exist stops the deploy, however it was named', () => {
  for (const [argv, shell] of [[['proxy', '--deploy-env=.env.deploy.nope'], {}], [['proxy'], { LITEGEN_DEPLOY_ENV: '.env.deploy.nope' }]]) {
    const { res, entries } = deploy([], { argv, shell });
    assert.equal(res.status, 1);
    assert.match(res.stderr, /Deploy env file not found: .*\.env\.deploy\.nope/);
    assert.deepEqual(entries, []);
  }
});

// ─── What the server is given ───────────

test('the API is published on the server itself only, and the deploy names its https address', () => {
  assert.deepEqual(composeBody.match(/^ +- "[^"]*:4000"$/gm), ['      - "127.0.0.1:4000:4000"']);
  const { res } = deploy(['proxy']);
  assert.match(res.stdout, /https:\/\/app\.example\.com\/api/);
  assert.equal(res.stdout.includes('http://host.invalid'), false);
});

test('an image is named by what it holds, so changed files are never taken for the last build', () => {
  const at = (main, scenario = {}) => deploy(['proxy'], {
    envFile: { PROXY_BUILD: 'ondroplet' },
    files: { 'litegen-core/src/main.rs': main, 'models/fal.yaml': 'models: []' },
    scenario: { changedFiles: true, ...scenario },
  });
  const imageOf = ({ written }) => /^LITEGEN_IMAGE='(.*)'$/m.exec(written['/opt/litegen/next/.env'])[1];
  const first = at('fn main() { one() }');
  assert.equal(first.res.status, 0, first.res.stderr);
  assert.match(imageOf(first), new RegExp(`^${IMAGE}-[0-9a-f]{12}$`));
  assert.equal(imageOf(at('fn main() { one() }')), imageOf(first));
  // Same commit, other changes, and the first build still on the server.
  const second = at('fn main() { two() }', { imagesBuilt: [IMAGE, imageOf(first)] });
  assert.equal(second.res.status, 0, second.res.stderr);
  assert.notEqual(imageOf(second), imageOf(first));
  assert.equal(second.remote.some((c) => /docker build .*-t /.test(c) && c.includes(` -t ${imageOf(second)} `)), true);
  // Built already: not built again.
  const again = at('fn main() { two() }', { imagesBuilt: [imageOf(second)] });
  assert.equal(again.remote.some((c) => c.includes('docker build')), false);
});

test("a build under way on the server is waited for only when it is this image's", () => {
  const running = (image) => deploy(['proxy'], {
    envFile: { PROXY_BUILD: 'ondroplet' },
    scenario: { processes: ['sshd: root@notty', `docker build --target server --build-arg LITEGEN_COMMIT=${SHA} -t ${image} -t ${LATEST} .`] },
  });
  const own = running(IMAGE);
  assert.equal(own.res.status, 0, own.res.stderr);
  assert.equal(own.remote.some((c) => c.includes('docker build -t') && !c.startsWith('pgrep')), false);
  // The same commit with other files: its image has a longer name.
  const other = running(`${IMAGE}-0123456789ab`);
  assert.equal(other.res.status, 0, other.res.stderr);
  assert.equal(other.remote.filter((c) => c.includes(`docker build --target server --build-arg LITEGEN_COMMIT=${SHA} -t ${IMAGE} -t`) && !c.startsWith('pgrep')).length, 1);
});

// A server with a database, and what its stack runs with as Compose reads its files.
const RUNNING = { volumes: ['litegen_litegen_db'], runsWith: { POSTGRES_PASSWORD: 'fake-db-password', LITEGEN__SECRETS_KEY: 'fake-secrets-key' } };
const runningWith = (settings) => ({ ...RUNNING, runsWith: { ...RUNNING.runsWith, ...settings } });

/** The deploy stopped before it built or wrote anything. */
function assertNothingDone({ res, remote, local, written }, message) {
  assert.equal(res.status, 1, message);
  assert.equal(local.some((c) => c.includes('docker')), false, message);
  assert.deepEqual(written, {}, message);
  assert.deepEqual(remote.filter((c) => / (?:pull|up|build)\b/.test(c)), [], message);
}

test('blank secrets are made for a server with no database yet, and saved', () => {
  const blank = { LITEGEN__MASTER_KEY: '', POSTGRES_PASSWORD: '', LITEGEN__SECRETS_KEY: '', LITEGEN__OBSERVABILITY__METRICS_TOKEN: '' };
  const { res, written, envFile, envFileMode } = deploy(['proxy'], { envFile: blank });
  assert.equal(res.status, 0, res.stderr);
  const kept = (name) => new RegExp(`^${name}=(.*)$`, 'm').exec(envFile())[1];
  assert.match(kept('LITEGEN__MASTER_KEY'), /^[0-9a-f]{64}$/);
  assert.match(kept('POSTGRES_PASSWORD'), /^[0-9a-f]{48}$/);
  assert.equal(Buffer.from(kept('LITEGEN__SECRETS_KEY'), 'base64').length, 32);
  assert.match(kept('LITEGEN__OBSERVABILITY__METRICS_TOKEN'), /^[0-9a-f]{64}$/);
  assert.equal(envFileMode(), '600');
  assert.equal(written['/opt/litegen/next/.env'].includes(`POSTGRES_PASSWORD='${kept('POSTGRES_PASSWORD')}'\n`), true);
  for (const name of ['LITEGEN__MASTER_KEY', 'LITEGEN__SECRETS_KEY', 'LITEGEN__OBSERVABILITY__METRICS_TOKEN']) {
    assert.equal(written['/opt/litegen/next/litegen.env'].includes(`${name}='${kept(name)}'\n`), true, name);
  }
  assert.equal(res.stdout.includes(kept('LITEGEN__MASTER_KEY')) || res.stdout.includes(kept('POSTGRES_PASSWORD')), false);
});

test('blank secrets are never made up for a server whose database was made with others', () => {
  // Its files may be gone, so that nothing says which.
  const run = deploy(['proxy'], { envFile: { POSTGRES_PASSWORD: '' }, scenario: { volumes: ['litegen_litegen_db'] } });
  assertNothingDone(run);
  assert.match(run.res.stderr, /POSTGRES_PASSWORD.*already has a database/);
  assert.match(run.envFile(), /^POSTGRES_PASSWORD=$/m);
});

test('a blank secrets key stops a deploy to a server that has one, and says where it is', () => {
  const blank = { LITEGEN__SECRETS_KEY: '' };
  const lost = deploy(['proxy'], { envFile: blank, scenario: runningWith({ LITEGEN__SECRETS_KEY: 'the-servers-own' }) });
  assertNothingDone(lost);
  assert.match(lost.res.stderr, /LITEGEN__SECRETS_KEY blank in \.env\.deploy.*they are in \/opt\/litegen there, in \.env or litegen\.env/);
  assert.equal((lost.res.stdout + lost.res.stderr).includes('the-servers-own'), false);
  // One that has none runs as it did.
  const none = deploy(['proxy'], { envFile: blank, scenario: runningWith({ LITEGEN__SECRETS_KEY: '' }) });
  assert.equal(none.res.status, 0, none.res.stderr);
});

test('a server from before the metrics had a token of their own goes on without one', () => {
  const run = deploy(['proxy'], { envFile: { LITEGEN__OBSERVABILITY__METRICS_TOKEN: '' }, scenario: runningWith({}) });
  assert.equal(run.res.status, 0, run.res.stderr);
  assert.doesNotMatch(Object.values(run.written).join('\n'), /METRICS_TOKEN/);
  assert.doesNotMatch(run.envFile(), /METRICS_TOKEN=./);
});

test("a password or a secrets key that isn't the server's stops the deploy, and says how to read the server's", () => {
  // An older deploy sent values bare, and Compose made something else of these.
  for (const [name, service, value, there] of [
    ['POSTGRES_PASSWORD', 'db', 'pa$$word', 'pa$word'],
    ['LITEGEN__SECRETS_KEY', 'litegen', 'c2VjcmV0', 'YW5vdGhlcg=='],
  ]) {
    const run = deploy(['proxy'], { envFile: { [name]: value }, scenario: runningWith({ [name]: there }) });
    assertNothingDone(run, value);
    assert.match(run.res.stderr, new RegExp(`${name} in \\.env\\.deploy isn't the one`), value);
    assert.equal(run.res.stderr.includes(`\ncd /opt/litegen && ${SINGLE} exec ${service} printenv ${name}\n`), true, value);
    for (const secret of [value, there]) assert.equal((run.res.stdout + run.res.stderr).includes(secret), false, value);
  }
  // Put in as the message says, it is the server's.
  const right = deploy(['proxy'], { envFile: { POSTGRES_PASSWORD: "'pa$word'" }, scenario: runningWith({ POSTGRES_PASSWORD: 'pa$word' }) });
  assert.equal(right.res.status, 0, right.res.stderr);
  assert.match(Object.values(right.written).join('\n'), /^POSTGRES_PASSWORD='pa\$word'$/m);
});

test('a deploy says which settings the server runs with that the env file is without', () => {
  const settings = { LITEGEN__MODE: 'hosted', FAL_KEY: 'fal-of-the-server', AWS_REGION: 'us-west-2', MESHY_API_KEY: 'msy-1' };
  // What the stack itself sets is no part of it, nor the database's address, which older ones set another way: in the file it would stop a deploy.
  const there = { ...settings, LITEGEN__SERVER__PORT: '4000', LITEGEN_DB_HOST: 'db', LITEGEN__DATABASE_URL: 'postgres://litegen:pw@db/litegen', RUST_LOG: 'info', LITEGEN__MASTER_KEY: 'fake-master-key', OPENAI_API_KEY: '' };
  const older = deploy(['proxy'], { envFile: { MESHY_API_KEY: 'msy-2', FAL_KEY: '' }, scenario: runningWith(there) });
  assert.equal(older.res.status, 0, older.res.stderr);
  assert.match(older.res.stdout, /runs with AWS_REGION, FAL_KEY, and LITEGEN__MODE, which \.env\.deploy doesn't have/);
  assert.doesNotMatch(older.res.stdout + older.res.stderr, /fal-of-the-server/);
  const same = deploy(['proxy'], { envFile: settings, scenario: runningWith(there) });
  assert.equal(same.res.status, 0, same.res.stderr);
  assert.doesNotMatch(same.res.stdout, /doesn't have/);
  // The stack of 23 December set these by itself, to what LiteGen does anyway: its owner never wrote them. Set otherwise they are the owner's.
  const byItself = { LITEGEN__MODE: 'single_tenant', LITEGEN__AUTH__ALLOW_PASSWORD: 'true', LITEGEN__IMAGE_STORAGE__BACKEND: 'local' };
  assert.doesNotMatch(deploy(['proxy'], { scenario: runningWith(byItself) }).res.stdout, /doesn't have/);
  assert.match(deploy(['proxy'], { scenario: runningWith({ ...byItself, LITEGEN__AUTH__ALLOW_PASSWORD: 'false' }) }).res.stdout, /runs with LITEGEN__AUTH__ALLOW_PASSWORD, which \.env\.deploy doesn't have/);
});

test('a running password with a quote in it goes to the server as it is', () => {
  for (const value of ["it's", 'ends-in-\\']) {
    const { res, written } = deploy(['proxy'], { envFile: { POSTGRES_PASSWORD: value }, scenario: runningWith({ POSTGRES_PASSWORD: value }) });
    assert.equal(res.status, 0, res.stderr);
    // Bare: between single quotes neither could end the value.
    assert.equal(Object.values(written).join('\n').split('\n').includes(`POSTGRES_PASSWORD=${value}`), true, value);
  }
});

test("every setting in the env file that isn't the deploy's own reaches litegen, and none of the deploy's own does", () => {
  const settings = {
    LITEGEN_REDIS_URL: 'rediss://default:pw@redis.invalid:6379',
    MESHY_API_KEY: 'msy-1',
    LITEGEN__LOGS__RETENTION_DAYS: '30',
    LITEGEN__OAUTH__CALLBACK_BASE: '"https://app.example.com/api"',
    LITEGEN__SERVER__PUBLIC_BASE_URL: '',
  };
  const own = { DO_API_KEY: 'do-own-secret', GHCR_TOKEN: 'ghcr-own-secret', DO_SSH_PASSPHRASE: 'ssh-own-secret', CLOUDFLARE_API_TOKEN: 'cf-own-secret', CLOUDFLARE_ACCOUNT_ID: 'cf-own-account' };
  const { res, written, remote, stdin } = deploy(['proxy'], { envFile: { ...settings, ...own }, shell: { OPENAI_API_KEY: 'the-developers-own' } });
  assert.equal(res.status, 0, res.stderr);
  assert.equal(written['/opt/litegen/next/litegen.env'], `${LITEGEN_ENV}LITEGEN_REDIS_URL='rediss://default:pw@redis.invalid:6379'
MESHY_API_KEY='msy-1'
LITEGEN__LOGS__RETENTION_DAYS='30'
LITEGEN__OAUTH__CALLBACK_BASE='https://app.example.com/api'
`);
  const everything = [...remote, ...Object.entries(stdin).filter(([cmd]) => cmd !== GHCR_LOGIN).map(([, body]) => body)].join('\n');
  for (const secret of [...Object.values(own), 'the-developers-own']) assert.equal(everything.includes(secret), false, secret);
  // Names are said, so that a missing one shows; values never are.
  assert.match(res.stdout, /MESHY_API_KEY/);
  assert.equal(res.stdout.includes('msy-1'), false);
});

test("a name litegen doesn't read stops the deploy: a token of something else is never put on the server", () => {
  const strangers = { STRIPE_SECRET_KEY: 'sk-of-another-project', NPM_TOKEN: 'npm-of-another-project' };
  const left = deploy(['proxy'], { envFile: { ...strangers, SOMETHING_BLANK: '' } });
  assertNothingDone(left, 'two tokens of other projects');
  assert.equal(left.res.status, 1);
  assert.match(left.res.stderr, /STRIPE_SECRET_KEY and NPM_TOKEN/);
  assert.match(left.res.stderr, /[Tt]ake them out/);
  assert.doesNotMatch(left.res.stdout + left.res.stderr, /another-project|SOMETHING_BLANK/);
});

test('a setting with one underscore stops the deploy: litegen would run without it, and say nothing', () => {
  const run = deploy(['proxy'], { envFile: { LITEGEN_MODE: 'hosted', LITEGEN_REDIS_URL: 'redis://redis.invalid' } });
  assertNothingDone(run, 'LITEGEN_MODE');
  assert.equal(run.res.status, 1);
  assert.match(run.res.stderr, /LITEGEN_MODE in \.env\.deploy is no setting.*LITEGEN__/s);
  assert.doesNotMatch(run.res.stderr, /LITEGEN_REDIS_URL/);
});

test('no install or build here is given a secret: the scripts of some 800 packages run in them', () => {
  const settings = {
    CLOUDFLARE_API_TOKEN: 'cf-own-secret', CLOUDFLARE_ACCOUNT_ID: 'cf-own-secret-account', OPENAI_API_KEY: 'sk-own-secret',
    HTTPS_PROXY: 'http://own-secret-proxy.invalid', NEXT_PUBLIC_SITE_URL: 'https://example.com',
  };
  for (const target of ['proxy', 'web', 'landing']) {
    const { res, entries } = deploy([target], { envFile: settings, shell: { LITEGEN__SECRETS_KEY: 'fake-secrets-key', LITEGEN_MASTER_KEY: 'fake-compose-key', GHCR_TOKEN: 'fake-ghcr-token' } });
    assert.equal(res.status, 0, res.stderr);
    const ran = entries.filter((e) => e.type === 'local');
    assert.ok(ran.length > 2, target);
    for (const { cmd, env } of ran) {
      const needs = cmd.includes('wrangler') ? ['cf-own-secret', 'cf-own-secret-account'] : [];
      assert.deepEqual(Object.values(env).filter((value) => /own-secret|fake-/.test(value) && !needs.includes(value)), [], `${target}: ${cmd}`);
      // What the site's build does read, it is given.
      if (/run build/.test(cmd) && env.NEXT_DIST_DIR) assert.equal(env.NEXT_PUBLIC_SITE_URL, 'https://example.com', `${target}: ${cmd}`);
    }
  }
});

test("the site's build is told to go on with files that are out of date, as its own error says it can be; the server isn't", () => {
  const keep = { LITEGEN_SYNC_KEEP_COMMITTED: '1' };
  for (const [envFile, shell] of [[{}, keep], [keep, {}]]) {
    const { res, entries } = deploy(['landing'], { envFile: { CLOUDFLARE_API_TOKEN: 'cf-token', CLOUDFLARE_ACCOUNT_ID: 'cf-account', ...envFile }, shell });
    assert.equal(res.status, 0, res.stderr);
    const build = entries.find((e) => e.type === 'local' && /run build/.test(e.cmd));
    assert.equal(build.env.LITEGEN_SYNC_KEEP_COMMITTED, '1');
  }
  const { res, written } = deploy(['proxy'], { envFile: keep });
  assert.equal(res.status, 0, res.stderr);
  assert.doesNotMatch(written['/opt/litegen/next/litegen.env'], /SYNC_KEEP/);
});

test("a proxy or a log level of this machine's own is no other value of the server's", () => {
  const { res, written } = deploy(['proxy'], { envFile: { HTTPS_PROXY: 'http://proxy.invalid', RUST_LOG: 'debug' }, shell: { HTTPS_PROXY: 'http://here.invalid', RUST_LOG: 'trace', AWS_REGION: 'us-west-2' } });
  assert.equal(res.status, 0, res.stderr);
  assert.match(written['/opt/litegen/next/litegen.env'], /^HTTPS_PROXY='http:\/\/proxy\.invalid'$/m);
  assert.match(written['/opt/litegen/next/litegen.env'], /^RUST_LOG='debug'$/m);
});

test("the log's own setting has its say", () => {
  // RUST_LOG beats it, and every deploy sent one.
  const sent = deploy(['proxy'], { envFile: { LITEGEN__OBSERVABILITY__LOG_LEVEL: 'debug' } }).written['/opt/litegen/next/litegen.env'];
  assert.match(sent, /^LITEGEN__OBSERVABILITY__LOG_LEVEL='debug'$/m);
  assert.doesNotMatch(sent, /^RUST_LOG=/m);
});

test('every variable litegen reads reaches it', () => {
  const server = readFileSync(join(REPO, SERVER_CONFIG), 'utf8');
  const [, list] = /const VENDOR_VARIABLES: [^=]+= &\[\n(.*?)\n\];/s.exec(server);
  const vendors = [...list.matchAll(/"([A-Z0-9_]+)",\s*"providers\./g)].map((m) => m[1]);
  assert.ok(vendors.length > 40, `${vendors.length} names read`);
  const others = ['LITEGEN__LOGS__RETENTION_DAYS', 'LITEGEN_S3_BUCKET', 'OTEL_EXPORTER_OTLP_ENDPOINT', 'RUST_LOG', 'AWS_ACCESS_KEY_ID', 'AWS_SECRET_ACCESS_KEY', 'HTTPS_PROXY', 'NO_PROXY'];
  const { res, written } = deploy(['proxy'], { envFile: Object.fromEntries([...vendors, ...others].map((name) => [name, 'x1'])) });
  assert.equal(res.status, 0, res.stderr);
  const sent = written['/opt/litegen/next/litegen.env'].split('\n');
  assert.deepEqual([...vendors, ...others].filter((name) => !sent.includes(`${name}='x1'`)), []);
});

test('a setting reaches litegen however its line in the list of them is laid out', () => {
  // The formatter breaks a long one over several lines, and it would have been taken for nobody's.
  const server = readFileSync(join(REPO, SERVER_CONFIG), 'utf8');
  const broken = server.replace(/\(\s*"FAL_KEY",\s*"providers\.fal\.api_key",?\s*\)/, '(\n        "FAL_KEY",\n        "providers.fal.api_key",\n    )');
  assert.notEqual(broken, server);
  const { res, written } = deploy(['proxy'], { envFile: { FAL_KEY: 'x1' }, files: { [SERVER_CONFIG]: broken } });
  assert.equal(res.status, 0, res.stderr);
  assert.match(written['/opt/litegen/next/litegen.env'], /^FAL_KEY='x1'$/m);
});

test("a shell that has run litegen here gives the server nothing: not a guide's sample master key, nor a flag for local use", () => {
  const { res, written } = deploy(['proxy'], { shell: { LITEGEN__ALLOW_NO_AUTH: 'true', LITEGEN__COOKIE_INSECURE_DEV: 'true' } });
  assert.equal(res.status, 0, res.stderr);
  assert.equal(written['/opt/litegen/next/litegen.env'], LITEGEN_ENV, 'the env file names neither');
  const two = deploy(['proxy'], { envFile: { LITEGEN__MASTER_KEY: 'the-real-one' }, shell: { LITEGEN__MASTER_KEY: 'your-secret-master-key' } });
  assertNothingDone(two, 'the shell and the file say two different things');
  assert.equal(two.res.status, 1);
  assert.match(two.res.stderr, /LITEGEN__MASTER_KEY/);
  assert.doesNotMatch(two.res.stdout + two.res.stderr, /the-real-one|your-secret-master-key/);
});

test("a secret the file leaves blank, to have one made, isn't taken from the shell: it may be a guide's sample", () => {
  for (const [name, value] of [['LITEGEN__MASTER_KEY', 'your-secret-master-key'], ['LITEGEN__SECRETS_KEY', 'c2FtcGxl'], ['POSTGRES_PASSWORD', 'postgres'], ['LITEGEN__MODE', 'hosted']]) {
    const run = deploy(['proxy'], { envFile: { [name]: '' }, shell: { [name]: value } });
    assertNothingDone(run, name);
    assert.match(run.res.stderr, new RegExp(`${name}: this shell has another value than \\.env\\.deploy.*unset ${name}`), name);
    assert.equal((run.res.stdout + run.res.stderr).includes(value), false, name);
  }
  // Nor is one whose line isn't there at all, as in a file older than the setting.
  for (const name of ['LITEGEN__MASTER_KEY', 'LITEGEN__SECRETS_KEY', 'POSTGRES_PASSWORD']) {
    for (const scenario of [{}, runningWith({ [name]: 'the-servers-own' })]) {
      const run = deploy(['proxy'], { envFile: { [name]: undefined }, shell: { [name]: 'the-shells-own' }, scenario });
      assertNothingDone(run, name);
      assert.match(run.res.stderr, new RegExp(name), name);
      assert.doesNotMatch(run.res.stdout + run.res.stderr, /the-shells-own|the-servers-own/, name);
    }
  }
});

test("what the sites' builds read stays here too, and is no stranger", () => {
  const { res, written } = deploy(['proxy'], { envFile: { NEXT_PUBLIC_SITE_URL: 'https://example.com', NEXT_PUBLIC_BASE_PATH: '/docs' } });
  assert.equal(res.status, 0, res.stderr);
  assert.equal(written['/opt/litegen/next/litegen.env'], LITEGEN_ENV);
});

test('`--help` says what there is, before anything is installed and whatever is wrong with the env file', () => {
  for (const options of [{ scenario: { noPackages: true } }, { envFile: { 'NOT A NAME': 'x' } }]) {
    for (const args of [['--help'], ['proxy', '--help'], []]) {
      const { res, entries } = deploy(args, options);
      assert.equal(res.status, 0, res.stderr);
      for (const target of ['provision', 'proxy', 'web', 'landing', 'all']) assert.match(res.stdout, new RegExp(`^    ${target} +\\S`, 'm'));
      assert.deepEqual(entries, []);
    }
  }
});

test('from a fresh checkout a deploy says which packages it lacks', () => {
  const { res } = deploy(['proxy'], { scenario: { noPackages: true } });
  assert.equal(res.status, 1);
  assert.match(res.stderr, /npm ci/);
  assert.doesNotMatch(res.stderr, /at Object|Require stack/);
});

test('the env file is written whole or not at all, and only when something in it changes', () => {
  const at = (ip) => {
    const run = deploy(['provision'], { envFile: { DO_DROPLET_IP: '192.0.2.1' }, scenario: { droplets: [{ id: 1, name: 'example-droplet', ip }] } });
    assert.equal(run.res.status, 0, run.res.stderr);
    return { ...run, files: readdirSync(run.root).filter((f) => f.startsWith('.env')) };
  };
  const same = at('192.0.2.1');
  assert.equal(same.envFileWritten(), false);
  const other = at('192.0.2.7');
  assert.match(other.envFile(), /^DO_DROPLET_IP=192\.0\.2\.7$/m);
  assert.deepEqual([other.envFileWritten(), other.envFileMode(), other.files], [true, '600', ['.env.deploy']]);
});

test('without its env file a deploy stops before it makes or builds anything, and says where the settings go', () => {
  const settings = { ...BASE_ENV, LITEGEN__MODE: 'hosted' };
  // `provision` saves the new server's address in one, which would then pass for a file somebody filled in.
  for (const target of ['provision', 'proxy', 'all']) {
    const run = deploy([target], { noFile: true, shell: settings });
    assert.equal(run.res.status, 1, target);
    assert.match(run.res.stderr, /no \.env\.deploy.*\.env\.deploy\.template/, target);
    assert.deepEqual(run.entries, [], target);
  }
});

test("litegen's settings that only the shell has are named, since the server gets none of them", () => {
  const { res, written } = deploy(['proxy'], { shell: { LITEGEN__MODE: 'hosted', OPENAI_API_KEY: 'sk-of-the-shell', AWS_PROFILE: 'work', EDITOR: 'vi' } });
  assert.equal(res.status, 0, res.stderr);
  const said = res.stdout + res.stderr;
  assert.match(said, /This shell also has LITEGEN__MODE and OPENAI_API_KEY\. Not in \.env\.deploy, they don't go to the server/);
  assert.doesNotMatch(said, /hosted|sk-of-the-shell|AWS_PROFILE|EDITOR/);
  assert.equal(Object.entries(written).find(([path]) => path.endsWith('/litegen.env'))[1], LITEGEN_ENV);
  assert.doesNotMatch(deploy(['proxy']).res.stdout, /this shell/i);
});

test('a full deploy looks at everything it will need before it makes a server', () => {
  const tokens = { CLOUDFLARE_API_TOKEN: 'fake-cf-token', CLOUDFLARE_ACCOUNT_ID: 'fake-cf-account' };
  for (const [envFile, says] of [
    [{ ...tokens, STRIPE_SECRET_KEY: 'sk-of-another-project' }, /STRIPE_SECRET_KEY/],
    [{ ...tokens, LITEGEN__SMTP_FROM: "it's$5" }, /LITEGEN__SMTP_FROM/],
    [{ ...tokens, POSTGRES_PASSWORD: "it's$5" }, /POSTGRES_PASSWORD/],
    [{ ...tokens, GHCR_TOKEN: undefined }, /GHCR_TOKEN/],
    [{ CLOUDFLARE_API_TOKEN: 'fake-cf-token' }, /CLOUDFLARE_ACCOUNT_ID/],
    [{ CLOUDFLARE_ACCOUNT_ID: 'fake-cf-account' }, /CLOUDFLARE_API_TOKEN/],
  ]) {
    const run = deploy(['all'], { envFile });
    assert.equal(run.res.status, 1, String(says));
    assert.match(run.res.stderr, says);
    assert.deepEqual(run.entries, [], String(says));
  }
});

test('old images that could not be removed are said, and no reason to call the deploy failed', () => {
  const { res, remote } = deploy(['proxy'], { scenario: { unfinished: "cutoff='" } });
  assert.equal(remote.at(-1), SINGLE_CLEANUP);
  assert.equal(res.status, 0, res.stderr);
  assert.match(res.stderr, /Old images may be left.*connection/);
  assert.match(res.stdout, /Proxy live/);
});

test('a site served over HTTPS is never told to send its sign-in cookies without it', () => {
  const left = deploy(['proxy'], { envFile: { LITEGEN__COOKIE_INSECURE_DEV: 'true' } });
  assertNothingDone(left, 'a leftover of the time before HTTPS');
  assert.equal(left.res.status, 1);
  assert.match(left.res.stderr, /LITEGEN__COOKIE_INSECURE_DEV/);
});

test("`export` before a name is no part of it, whether or not the shell has read the file too", () => {
  const own = { DO_API_KEY: 'do-own-secret', GHCR_TOKEN: 'ghcr-own-secret', CLOUDFLARE_API_TOKEN: 'cf-own-secret' };
  const exported = Object.entries({ ...own, LITEGEN__MODE: 'hosted' }).flatMap(([name, value]) => [[name, undefined], [`export ${name}`, value]]);
  for (const shell of [own, {}]) {
    const { res, written } = deploy(['proxy'], { envFile: Object.fromEntries(exported), shell });
    assert.equal(res.status, 0, res.stderr);
    const [sent] = Object.entries(written).filter(([path]) => path.endsWith('/litegen.env')).map(([, body]) => body);
    assert.equal(sent, `${LITEGEN_ENV}LITEGEN__MODE='hosted'\n`);
  }
});

test('a blank secret behind an `export` is filled in where it stands', () => {
  const { res, envFile } = deploy(['proxy'], { envFile: { POSTGRES_PASSWORD: undefined, 'export POSTGRES_PASSWORD': '' } });
  assert.equal(res.status, 0, res.stderr);
  assert.match(envFile(), /^export POSTGRES_PASSWORD=[0-9a-f]{48}$/m);
  assert.equal(envFile().match(/POSTGRES_PASSWORD/g).length, 1);
});

test('so is one in a file whose lines end as Windows ends them', () => {
  const { res, envFile } = deploy(['proxy'], { envFile: { POSTGRES_PASSWORD: '\r' } });
  assert.equal(res.status, 0, res.stderr);
  assert.match(envFile(), /^POSTGRES_PASSWORD=[0-9a-f]{48}$/m);
  assert.equal(envFile().match(/POSTGRES_PASSWORD/g).length, 1);
});

test('a name may hold a hyphen or a dot, as those of the headers a provider is sent do', () => {
  const { res, written } = deploy(['proxy'], {
    envFile: { 'LITEGEN__PROVIDERS__OPENAI__EXTRA_HEADERS__CF-AIG-AUTHORIZATION': 'Bearer token-1', 'LITEGEN__PROVIDERS__FAL__EXTRA_HEADERS__X.TEAM': 'art' },
  });
  assert.equal(res.status, 0, res.stderr);
  const sent = Object.values(written).join('\n').split('\n');
  for (const line of ["LITEGEN__PROVIDERS__OPENAI__EXTRA_HEADERS__CF-AIG-AUTHORIZATION='Bearer token-1'", "LITEGEN__PROVIDERS__FAL__EXTRA_HEADERS__X.TEAM='art'"]) {
    assert.equal(sent.includes(line), true, line);
  }
});

test("a line of the env file whose name isn't one stops the deploy, and only its number is said", () => {
  for (const name of ['LITEGEN MODE', '- LITEGEN__MODE', 'MIIEvQ+/x', '2FA_SECRET', '']) {
    const { res, entries } = deploy(['proxy'], { envFile: { [name]: 'a-secret-value' } });
    assert.equal(res.status, 1, name);
    assert.match(res.stderr, new RegExp(`[Ll]ine ${Object.keys(BASE_ENV).length + 1} of \\.env\\.deploy`), name);
    assert.equal(/a-secret-value|MIIEvQ/.test(res.stdout + res.stderr), false, name);
    assert.deepEqual(entries, [], name);
  }
});

test("so does a line that isn't NAME=value, or that holds half a value", () => {
  const second = Object.keys(BASE_ENV).length + 2;
  for (const line of ['LITEGEN__MODE: a-secret-value', 'LITEGEN__MODE a-secret-value', 'export LITEGEN__MODE', 'FAL_KEY="a-secret-value\nand its other half"', "FAL_KEY='a-secret-value", 'FAL_KEY="a-secret-value" and more']) {
    const { res, entries } = deploy(['proxy'], { envFile: { MESHY_API_KEY: `msy-1\n${line}` } });
    assert.equal(res.status, 1, line);
    assert.match(res.stderr, new RegExp(`[Ll]ine ${second} of \\.env\\.deploy`), line);
    assert.equal(/a-secret-value|FAL_KEY|LITEGEN__MODE/.test(res.stdout + res.stderr), false, line);
    assert.deepEqual(entries, [], line);
  }
});

test('a name that stands twice in the env file with two values stops the deploy, which says where', () => {
  const twice = deploy(['proxy'], { envFile: { LITEGEN__MODE: 'hosted', 'export LITEGEN__MODE': 'single_tenant' } });
  assert.equal(twice.res.status, 1);
  const line = Object.keys(BASE_ENV).length + 1;
  assert.match(twice.res.stderr, new RegExp(`LITEGEN__MODE.*lines ${line} and ${line + 1} of \\.env\\.deploy`));
  assert.doesNotMatch(twice.res.stderr, /hosted|single_tenant|unset/);
  assert.deepEqual(twice.entries, []);
  assert.equal(deploy(['proxy'], { envFile: { LITEGEN__MODE: 'hosted', 'export LITEGEN__MODE': 'hosted' } }).res.status, 0);
  // A blank one says nothing, as everywhere else: the template has a line for each of its names.
  for (const envFile of [{ LITEGEN__MODE: '', 'export LITEGEN__MODE': 'hosted' }, { LITEGEN__MODE: 'hosted', 'export LITEGEN__MODE': '' }]) {
    const { res, written } = deploy(['proxy'], { envFile });
    assert.equal(res.status, 0, res.stderr);
    assert.match(Object.values(written).join('\n'), /^LITEGEN__MODE='hosted'$/m);
  }
});

test('a bare value in the env file ends at a blank followed by a #, as Compose reads one', () => {
  const { res, written } = deploy(['proxy'], {
    envFile: {
      POSTGRES_PASSWORD: 'abc   # the database',
      LITEGEN__MODE: 'hosted\t# multi-tenant',
      LITEGEN_CORS_ORIGINS: '"https://app.example.com"  # the dashboard\'s',
      LITEGEN__SERVER__PUBLIC_BASE_URL: '  # none',
      MESHY_API_KEY: "'a #b'",
      FAL_KEY: 'c#d',
    },
  });
  assert.equal(res.status, 0, res.stderr);
  const sent = Object.values(written).join('\n');
  for (const line of ["POSTGRES_PASSWORD='abc'", "LITEGEN__MODE='hosted'", "LITEGEN_CORS_ORIGINS='https://app.example.com'", "MESHY_API_KEY='a #b'", "FAL_KEY='c#d'"]) {
    assert.equal(sent.split('\n').includes(line), true, line);
  }
  assert.equal(sent.includes('PUBLIC_BASE_URL'), false);
});

test('no secret is in a command, where the process list shows it, nor changed on the way', () => {
  const secrets = { LITEGEN__MASTER_KEY: 'a$b${HOME} #c"d', POSTGRES_PASSWORD: 'p/@:?#$x', LITEGEN__SECRETS_KEY: 'c2VjcmV0', GHCR_TOKEN: 'ghcr$token' };
  // Quoted in the env file, since a bare value would end before the #.
  const { res, remote, written, stdin } = deploy(['proxy'], { envFile: { ...secrets, LITEGEN__MASTER_KEY: `'${secrets.LITEGEN__MASTER_KEY}'` } });
  assert.equal(res.status, 0, res.stderr);
  for (const secret of Object.values(secrets)) assert.deepEqual(remote.filter((c) => c.includes(secret)), []);
  assert.equal(stdin[GHCR_LOGIN], 'ghcr$token');
  // Single quotes: Compose reads what is between them as it stands.
  assert.equal(written['/opt/litegen/next/litegen.env'].includes(`LITEGEN__MASTER_KEY='a$b\${HOME} #c"d'\n`), true);
  assert.equal(written['/opt/litegen/next/.env'].endsWith("POSTGRES_PASSWORD='p/@:?#$x'\n"), true);
  // As parts, litegen encodes the password itself; in a URL, a / or an @ broke it.
  assert.match(composeBody, /^ +LITEGEN_DB_PASSWORD: "\$\{POSTGRES_PASSWORD:\?/m);
  assert.equal(/postgres:\/\//.test(composeBody), false);
});

test("a value the server's env file can't carry, or a database setting, stops the deploy before it builds", () => {
  for (const [envFile, says] of [
    [{ LITEGEN__MASTER_KEY: "it's $5" }, /LITEGEN__MASTER_KEY.*quote/],
    [{ POSTGRES_PASSWORD: '$ends-in-\\' }, /POSTGRES_PASSWORD.*backslash/],
    // The stack runs its own Postgres, which the backup dumps.
    [{ LITEGEN_DATABASE_URL: 'postgres://elsewhere.invalid/litegen' }, /LITEGEN_DATABASE_URL.*own Postgres/],
    [{ LITEGEN_DB_HOST: 'elsewhere.invalid' }, /LITEGEN_DB_HOST.*own Postgres/],
    [{ LITEGEN__DATABASE_URL: 'postgres://elsewhere.invalid/litegen' }, /LITEGEN__DATABASE_URL.*own Postgres/],
  ]) {
    const { res, remote, local } = deploy(['proxy'], { envFile });
    assert.equal(res.status, 1, JSON.stringify(envFile));
    assert.match(res.stderr, says);
    assert.equal(local.some((c) => c.includes('docker')), false);
    assert.deepEqual(remote.filter((c) => c.includes('compose')), []);
  }
});

test("litegen's metrics ask for a key unless the env file says otherwise", () => {
  const line = ({ written }) => written['/opt/litegen/next/litegen.env'].match(/^LITEGEN__OBSERVABILITY__METRICS_REQUIRE_AUTH=.*$/gm);
  assert.deepEqual(line(deploy(['proxy'])), ["LITEGEN__OBSERVABILITY__METRICS_REQUIRE_AUTH='true'"]);
  assert.deepEqual(
    line(deploy(['proxy'], { envFile: { LITEGEN__OBSERVABILITY__METRICS_REQUIRE_AUTH: 'false' } })),
    ["LITEGEN__OBSERVABILITY__METRICS_REQUIRE_AUTH='false'"],
  );
});

test("litegen's log is one JSON object a line unless the env file says otherwise", () => {
  const line = ({ written }) => written['/opt/litegen/next/litegen.env'].match(/^LITEGEN__OBSERVABILITY__JSON_LOGS=.*$/gm);
  assert.deepEqual(line(deploy(['proxy'])), ["LITEGEN__OBSERVABILITY__JSON_LOGS='true'"]);
  assert.deepEqual(line(deploy(['proxy'], { envFile: { LITEGEN__OBSERVABILITY__JSON_LOGS: 'false' } })), ["LITEGEN__OBSERVABILITY__JSON_LOGS='false'"]);
});

test('the whole dashboard keeps out of frames, sniffing and plain http', () => {
  for (const file of ['Caddyfile', 'Caddyfile.visgotti']) {
    const text = readFileSync(join(REPO, 'deploy', file), 'utf8');
    const dashboard = text.slice(text.lastIndexOf('    handle {'));
    for (const header of [/Content-Security-Policy "[^"]*frame-ancestors 'none'"/, /X-Frame-Options "DENY"/, /X-Content-Type-Options "nosniff"/, /Strict-Transport-Security "max-age=\d{8}"/]) {
      assert.match(dashboard, header, file);
    }
    assert.equal(dashboard.includes('@consent'), false, file);
  }
});

// ─── Shared mode ─────────────────────────────────────────────────────────────

test('shared `proxy` (ghcr) sends the exact commands and publishes nothing', () => {
  const { res, remote, puts, written } = deploy(['proxy'], { envFile: SHARED_ENV, named: true });
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(puts, []);
  assert.deepEqual(remote, [
    VOLUMES,
    ENSURE_DOCKER,
    GHCR_LOGIN,
    waitingDir('/opt/example-stack'),
    saved('/opt/example-stack/next/docker-compose.prod.yml'),
    saved('/opt/example-stack/next/docker-compose.shared.yml'),
    savedSecret('/opt/example-stack/next/.env'),
    savedSecret('/opt/example-stack/next/litegen.env'),
    `cd /opt/example-stack/next\ncfg=$(${COMPOSE} config --no-interpolate --format json) || exit 1\ncase "$cfg" in *'"published"'*) echo 'shared stack example-stack would publish a host port; refusing to start it' >&2; exit 1;; esac`,
    `cd /opt/example-stack/next && ${COMPOSE} pull`,
    saved('/opt/example-stack/backup.sh'),
    backupCommand(SHARED_STACK, DUMP),
    startScript(SHARED_STACK, ['docker-compose.prod.yml', 'docker-compose.shared.yml', '.env', 'litegen.env'], DUMP),
    `cd /opt/example-stack && ${COMPOSE} exec -T litegen wget -qO- http://127.0.0.1:4000/health/live >/dev/null`,
    whichRuns('/opt/example-stack', COMPOSE),
    nightlyBackupScript(SHARED_STACK, true),
    CLEANUP,
  ]);
  assert.deepEqual(written, {
    '/opt/example-stack/next/docker-compose.prod.yml': composeBody,
    '/opt/example-stack/next/docker-compose.shared.yml': overlayBody,
    '/opt/example-stack/next/.env': `LITEGEN_IMAGE='${IMAGE}'\nPOSTGRES_PASSWORD='fake-db-password'\nLITEGEN_EDGE_ALIAS='example-stack-api'\n`,
    '/opt/example-stack/next/litegen.env': LITEGEN_ENV,
    '/opt/example-stack/backup.sh': databaseBackupScript(SHARED_STACK),
  });
  assertNoSingleHostResidue(remote, puts);
});

test('shared `proxy` (ondroplet) builds inside the stack directory', () => {
  const { res, remote, puts, local } = deploy(['proxy'], {
    envFile: { ...SHARED_ENV, PROXY_BUILD: 'ondroplet' },
    named: true,
  });
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(puts, ['/opt/example-stack/ctx.tgz']);
  assert.equal(local.some((c) => c.includes('docker buildx')), false);
  assert.deepEqual(remote.slice(2, 10), [
    `docker image inspect ${IMAGE} >/dev/null 2>&1 && echo yes || echo no`,
    `pgrep -f "[d]ocker build .*-t ${IMAGE} " >/dev/null 2>&1 && echo yes || echo no`,
    swapForABuildScript(),
    'rm -rf /opt/example-stack/build && mkdir -p /opt/example-stack/build',
    'tar xzf /opt/example-stack/ctx.tgz -C /opt/example-stack/build',
    `cd /opt/example-stack/build && rm -f build.status build.log &&      setsid sh -c 'docker build --target server --build-arg LITEGEN_COMMIT=${SHA} -t ${IMAGE} -t ${LATEST} . > build.log 2>&1; echo $? > build.status' < /dev/null > /dev/null 2>&1 &`,
    'cat /opt/example-stack/build/build.status 2>/dev/null',
    waitingDir('/opt/example-stack'),
  ]);
  assert.equal(remote.includes(startScript(SHARED_STACK, ['docker-compose.prod.yml', 'docker-compose.shared.yml', '.env', 'litegen.env'], DUMP)), true);
  assert.deepEqual(remote.filter((c) => c.includes(' pull')), []);
  assertNoSingleHostResidue(remote, puts);
});

test('shared `proxy` aborts with the stack logs when the health check fails', () => {
  const { res, remote } = deploy(['proxy'], { envFile: SHARED_ENV, named: true, scenario: { healthFails: true } });
  assert.equal(res.status, 1);
  assert.match(res.stderr, /proxy failed its \/health\/live check/);
  assert.equal(remote.filter((c) => c.endsWith('/health/live >/dev/null')).length, 40);
  assert.equal(remote.at(-1), `cd /opt/example-stack && ${COMPOSE} logs --tail 80`);
});

test('shared `web` publishes to the site directory with no compose and no Caddy service', () => {
  const { res, remote, puts, written } = deploy(['web'], {
    envFile: { ...SHARED_ENV, LITEGEN_CADDYFILE: 'Caddyfile.example', LITEGEN_SHARED_DNS_TOKEN_ENV: 'CF_TOKEN_A' },
    named: true,
    caddyfile: `{
    email ops@example.com
}

app.example.com {
    handle_path /api/* {
        reverse_proxy litegen:4000
    }
    handle {
        root * /srv/app
        try_files {path} /index.html
        file_server
    }
}

example.com {
    root * /srv/landing
    file_server
}
`,
  });
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(puts, [
    '/opt/example-stack/litegen-dashboard-dist.tgz',
    '/opt/example-stack/litegen-landing-dist.tgz',
  ]);
  assert.deepEqual(remote, [
    'mkdir -p /opt/example-stack /opt/sites/example-stack',
    saved('/opt/sites/example-stack/Caddyfile.next'),
    PUBLISH,
  ]);
  assert.equal(written['/opt/sites/example-stack/Caddyfile.next'], `# Generated by deploy.js for shared stack example-stack. Do not edit on the host.
app.example.com {
    tls {
        dns cloudflare {env.CF_TOKEN_A}
    }
    handle_path /api/* {
        reverse_proxy example-stack-api:4000
    }
    handle {
        root * /sites/example-stack/app
        try_files {path} /index.html
        file_server
    }
}

example.com {
    tls {
        dns cloudflare {env.CF_TOKEN_A}
    }
    root * /sites/example-stack/landing
    file_server
}
`);
  assertNoSingleHostResidue(remote, puts);
});

test("`web` builds the site on this checkout's SDK and its locked packages, whatever was built or installed before", () => {
  const { res, entries } = deploy(['web']);
  assert.equal(res.status, 0, res.stderr);
  const [install, build] = ['npm ci --no-audit --no-fund', 'npm run build'];
  assert.deepEqual(entries.filter((e) => e.dir !== undefined).map((e) => [e.dir, e.cmd]), [
    ['sdks/typescript', install], ['sdks/typescript', build], ['packages/3d-viewer', install], ['dashboard', install], ['dashboard', build],
    ['apps/landing', install], ['apps/landing', build],
  ]);
});

test('two stacks on one host share no directory, project or alias', () => {
  const a = deploy(['proxy'], { envFile: { LITEGEN_SHARED_STACK: 'stack-a' }, named: true });
  const b = deploy(['proxy'], { envFile: { LITEGEN_SHARED_STACK: 'stack-b' }, named: true });
  assert.equal(a.res.status, 0, a.res.stderr);
  assert.equal(b.res.status, 0, b.res.stderr);
  const up = (s) => {
    const compose = `docker compose -p ${s} --env-file .env -f docker-compose.prod.yml -f docker-compose.shared.yml`;
    return startScript({ remoteDir: `/opt/${s}`, project: s, compose }, ['docker-compose.prod.yml', 'docker-compose.shared.yml', '.env', 'litegen.env'], DUMP);
  };
  assert.equal(a.remote.filter((c) => c === up('stack-a')).length, 1);
  assert.equal(b.remote.filter((c) => c === up('stack-b')).length, 1);
  // Everything except the image cleanup and generic host setup names only its stack.
  const stackLines = (r) => r.remote.filter((c) => c.includes('/opt/'));
  assert.deepEqual(stackLines(a).filter((c) => c.includes('stack-b')), []);
  assert.deepEqual(stackLines(b).filter((c) => c.includes('stack-a')), []);
  assert.match(a.written['/opt/stack-a/next/.env'], /^LITEGEN_EDGE_ALIAS='stack-a-api'$/m);
  assert.match(b.written['/opt/stack-b/next/.env'], /^LITEGEN_EDGE_ALIAS='stack-b-api'$/m);
});

test('shared mode refuses `provision`, which would create and bill a new droplet', () => {
  const { res, entries } = deploy(['provision'], { envFile: SHARED_ENV, named: true });
  assert.equal(res.status, 1);
  assert.match(res.stderr, /shared stack example-stack runs on an existing host/);
  assert.deepEqual(entries, []);
});

test('shared `all` skips provisioning and still runs proxy, web and landing', () => {
  const { res, entries, remote, local } = deploy(['all'], {
    envFile: { ...SHARED_ENV, CLOUDFLARE_API_TOKEN: 'fake-cf-token', CLOUDFLARE_ACCOUNT_ID: 'fake-cf-account' },
    named: true,
  });
  assert.equal(res.status, 0, res.stderr);
  assert.equal(res.stdout.includes('Provisioning DigitalOcean droplet'), false);
  assert.deepEqual([...new Set(entries.filter((e) => e.type === 'connect').map((e) => e.host))], [HOST]);
  assert.deepEqual(remote.slice(0, 2), [VOLUMES, ENSURE_DOCKER]);
  assert.equal(remote.at(-1), PUBLISH);
  assert.equal(
    local.at(-1),
    'npx --yes wrangler pages deploy apps/landing/out --project-name=example-landing --branch=main --commit-dirty=true',
  );
});

test('an invalid stack name stops the deploy before anything runs', () => {
  const { res, entries } = deploy(['proxy'], { envFile: { LITEGEN_SHARED_STACK: 'Bad_Name' }, named: true });
  assert.equal(res.status, 1);
  assert.match(res.stderr, /not a valid stack name/);
  assert.deepEqual(entries, []);
});
