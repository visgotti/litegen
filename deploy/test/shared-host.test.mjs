// The remote scripts deploy.js sends, run for real under sh and dash against a fake
// docker CLI; and shared-host mode's config and Caddyfile rendering.
// Run: npm run test:deploy
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import {
  chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, symlinkSync, writeFileSync,
} from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const {
  resolveSharedConfig, composeCommand, noPublishedPortsCheck, healthCommand, imageCleanupCommand, renderSiteCaddyfile,
  sitePublishScript, ownSite, dumpName, databaseBackupScript, backupCommand, nightlyBackupScript, startScript, stackSettingsCommand, swapForABuildScript,
} = require('../shared-host.js');

const here = dirname(fileURLToPath(import.meta.url));
const DEPLOY_DIR = resolve(here, '..');
const REPO = resolve(DEPLOY_DIR, '..');
const FAKE_DOCKER = join(here, 'helpers', 'fake-docker.cjs');

// Inside the repo's gitignored .artifacts/, never the OS temp directory.
mkdirSync(join(REPO, '.artifacts'), { recursive: true });
const SANDBOX = mkdtempSync(join(REPO, '.artifacts', 'deploy-shared-'));
after(() => rmSync(SANDBOX, { recursive: true, force: true }));

const SHELLS = ['/bin/sh', '/bin/dash'];
const shared = (extra = {}) => resolveSharedConfig({ LITEGEN_SHARED_STACK: 'example-stack', ...extra });

// ─── resolveSharedConfig ─────────────────────────────────────────────────────

test('an absent or blank setting means single-host mode', () => {
  assert.equal(resolveSharedConfig({}), null);
  assert.equal(resolveSharedConfig({ LITEGEN_SHARED_STACK: '' }), null);
  assert.equal(resolveSharedConfig({ LITEGEN_SHARED_STACK: '   ' }), null);
});

test('a stack name derives every path, project and alias', () => {
  assert.deepEqual(shared(), {
    stack: 'example-stack',
    remoteDir: '/opt/example-stack',
    siteDir: '/opt/sites/example-stack',
    edgeSiteDir: '/sites/example-stack',
    apiAlias: 'example-stack-api',
    dnsTokenEnv: null,
  });
  assert.equal(shared({ LITEGEN_SHARED_DNS_TOKEN_ENV: 'CF_TOKEN_A' }).dnsTokenEnv, 'CF_TOKEN_A');
});

test('unsafe stack names are refused', () => {
  for (const bad of ['Upper', '-lead', 'trail-', 'a_b', 'a/b', '../etc', 'a b', 'a;b', 'x'.repeat(60)]) {
    assert.throws(() => resolveSharedConfig({ LITEGEN_SHARED_STACK: bad }), /not a valid stack name/, bad);
  }
  assert.equal(resolveSharedConfig({ LITEGEN_SHARED_STACK: 'x'.repeat(59) }).apiAlias, `${'x'.repeat(59)}-api`);
});

test('stack names that collide with host directories are refused', () => {
  for (const reserved of ['edge', 'sites', 'litegen']) {
    assert.throws(() => resolveSharedConfig({ LITEGEN_SHARED_STACK: reserved }), /is reserved/, reserved);
  }
});

test('a DNS token setting must be a variable name, never a value', () => {
  for (const bad of ['abc123', 'A-B', 'A B', '{env.A}']) {
    assert.throws(() => shared({ LITEGEN_SHARED_DNS_TOKEN_ENV: bad }), /not an environment variable name/, bad);
  }
});

// ─── Commands ────────────────────────────────────────────────────────────────

test('compose, health and port-guard commands are exact', () => {
  const compose = 'docker compose -p example-stack --env-file .env -f docker-compose.prod.yml -f docker-compose.shared.yml';
  assert.equal(composeCommand(shared()), compose);
  assert.equal(
    healthCommand(shared()),
    `cd /opt/example-stack && ${compose} exec -T litegen wget -qO- http://127.0.0.1:4000/health/live >/dev/null`,
  );
  assert.equal(noPublishedPortsCheck(shared()), [
    'cd /opt/example-stack/next',
    `cfg=$(${compose} config --no-interpolate --format json) || exit 1`,
    `case "$cfg" in *'"published"'*) echo 'shared stack example-stack would publish a host port; refusing to start it' >&2; exit 1;; esac`,
  ].join('\n'));
});

test('the compose overlay clears ports and joins edge under the alias', () => {
  const lines = readFileSync(join(DEPLOY_DIR, 'docker-compose.shared.yml'), 'utf8')
    .split('\n')
    .filter((l) => l.trim() && !l.trim().startsWith('#'));
  assert.deepEqual(lines, [
    'services:',
    '  litegen:',
    '    ports: !reset []',
    '    networks:',
    '      default:',
    '      edge:',
    '        aliases:',
    '          - ${LITEGEN_EDGE_ALIAS:?LITEGEN_EDGE_ALIAS must be set}',
    'networks:',
    '  edge:',
    '    external: true',
  ]);
});

test('on a shared host the image cleanup never runs a prune and names only its own repository', () => {
  const { remoteDir } = shared();
  const cmd = imageCleanupCommand({ remoteDir, imageRepo: 'ghcr.io/example-owner/litegen' }, Date.parse('2026-01-15T12:00:00.000Z'));
  assert.equal(cmd.includes('prune'), false);
  assert.equal(cmd.split('\n')[1], "repo='ghcr.io/example-owner/litegen'");
  assert.equal(cmd.split('\n')[2], "cutoff='2026-01-08T12:00:00.000Z'");
  assert.equal(cmd.split('\n').at(-1), ') >/dev/null 2>&1 || true');
  assert.throws(() => imageCleanupCommand({ remoteDir, imageRepo: "x'; rm -rf /" }, 0), /odd repository/);
});

// ─── renderSiteCaddyfile ─────────────────────────────────────────────────────

const PUBLIC_SHAPE = `{
    email ops@example.com
}

www.example.com {
    redir https://example.com{uri} permanent
}

example.com {
    root * /srv/landing
    encode gzip
    # a comment that mentions /srv/landing
    try_files {path} {path}.html {path}/index.html /en.html
    file_server
}

app.example.com {
    handle_path /api/* {
        reverse_proxy litegen:4000
    }
    handle {
        root * /srv/app
        try_files {path} /index.html
        file_server
        encode gzip
    }
}
`;

const PRIVATE_SHAPE = `# Single-domain file.
{
    email ops@example.com
}

private.example.com {
    handle_path /api/* {
        reverse_proxy litegen:4000
    }
    handle {
        root * /srv/app
        try_files {path} /index.html
        file_server
        encode gzip
    }
}
`;

test('the landing + app + www shape renders exactly', () => {
  assert.equal(renderSiteCaddyfile(PUBLIC_SHAPE, shared()), `# Generated by deploy.js for shared stack example-stack. Do not edit on the host.
www.example.com {
    redir https://example.com{uri} permanent
}

example.com {
    root * /sites/example-stack/landing
    encode gzip
    try_files {path} {path}.html {path}/index.html /en.html
    file_server
}

app.example.com {
    handle_path /api/* {
        reverse_proxy example-stack-api:4000
    }
    handle {
        root * /sites/example-stack/app
        try_files {path} /index.html
        file_server
        encode gzip
    }
}
`);
});

test('the single-domain shape renders exactly, with DNS-01 when a token variable is set', () => {
  assert.equal(
    renderSiteCaddyfile(PRIVATE_SHAPE, shared({ LITEGEN_SHARED_DNS_TOKEN_ENV: 'CF_TOKEN_A' })),
    `# Generated by deploy.js for shared stack example-stack. Do not edit on the host.
private.example.com {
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
        encode gzip
    }
}
`,
  );
});

test('every Caddyfile in the repo renders with its site addresses intact', () => {
  const files = readdirSync(DEPLOY_DIR).filter((f) => f.startsWith('Caddyfile'));
  assert.equal(files.length, 2);
  const addresses = (text) => text.split('\n').filter((l) => /^\S.*\{$/.test(l) && l !== '{');
  for (const file of files) {
    const source = readFileSync(join(DEPLOY_DIR, file), 'utf8');
    const rendered = renderSiteCaddyfile(source, shared());
    assert.deepEqual(addresses(rendered), addresses(source), file);
    assert.equal(rendered.includes('email'), false, file);
    assert.equal(rendered.includes('/srv/'), false, file);
    assert.equal(/\slitegen:4000/.test(rendered), false, file);
    assert.equal(
      rendered.split('\n').filter((l) => l.trim() === 'reverse_proxy example-stack-api:4000').length,
      source.split('\n').filter((l) => l.trim() === 'reverse_proxy litegen:4000').length,
      file,
    );
  }
});

test('anything the edge could not carry is refused, not dropped', () => {
  const render = (src) => () => renderSiteCaddyfile(src, shared());
  assert.throws(render('{\n    debug\n}\na.example.com {\n    file_server\n}\n'), /global option "debug"/);
  assert.throws(render('a.example.com {\n    root * /srv/other\n}\n'), /"\/srv\/other" has no shared-host equivalent/);
  assert.throws(render('(snip) {\n    encode gzip\n}\n'), /unsupported top-level line/);
  assert.throws(render('import other\n'), /unsupported top-level line/);
  assert.throws(render('a.example.com {\n    file_server\n'), /unbalanced braces/);
  assert.throws(render('# nothing\n'), /no site blocks/);
  assert.throws(render('a.example.com {\n    file_server\n}\n{\n    email a@example.com\n}\n'), /must come first/);
});

// ─── Generated scripts, run for real ─────────────────────────────────────────

/** The arguments that run a script with nobody there to read what it says, as after a connection that dropped. */
const unread = (shell, script) => ['-c', '"$0" -c "$1" 2>&1 | :', shell, script];

function fakeBin(dir) {
  const bin = join(dir, 'bin');
  mkdirSync(bin, { recursive: true });
  const docker = join(bin, 'docker');
  // `--`: Node would take compose's own `--env-file` for its option of that name.
  writeFileSync(docker, `#!/bin/sh\nexec "${process.execPath}" -- "${FAKE_DOCKER}" "$@"\n`);
  chmodSync(docker, 0o755);
  // The scripts pause between tries; a test doesn't.
  writeFileSync(join(bin, 'sleep'), '#!/bin/sh\nexit 0\n');
  chmodSync(join(bin, 'sleep'), 0o755);
  return bin;
}

function makeTarball(dir, name, fileName, body) {
  const src = join(dir, `${name}-src`, 'dist');
  mkdirSync(src, { recursive: true });
  writeFileSync(join(src, fileName), body);
  const tgz = join(dir, `${name}.tgz`);
  execFileSync('tar', ['-C', join(dir, `${name}-src`), '-czf', tgz, 'dist']);
  return tgz;
}

// `own`: the single host's site, behind the stack's own Caddy instead of the edge's. `upgraded`: that
// Caddy runs already, by the compose file from before, and serves other folders than the site's.
function siteFixture(label, shell, { previous, failOn, own = false, upgraded = false, notUpYet = 0, brokenArchive = false, dropped = false } = {}) {
  const dir = mkdtempSync(join(SANDBOX, `${label}-`));
  const target = own ? ownSite(dir) : { ...shared(), siteDir: join(dir, 'sites', 'example-stack') };
  const { siteDir } = target;
  mkdirSync(siteDir, { recursive: true });
  if (previous) {
    writeFileSync(join(siteDir, 'Caddyfile'), previous);
    for (const d of ['app', 'landing']) {
      mkdirSync(join(siteDir, d));
      writeFileSync(join(siteDir, d, 'old.html'), `old ${d}`);
    }
  }
  writeFileSync(join(siteDir, 'Caddyfile.next'), 'NEW SITE\n');
  if (own) {
    writeFileSync(join(dir, 'docker-compose.web.yml.next'), 'NEW WEB\n');
    writeFileSync(join(dir, '.env'), "LITEGEN_IMAGE='example/litegen:waiting'\n");
  }
  if (own && (previous || upgraded)) writeFileSync(join(dir, 'docker-compose.web.yml'), 'OLD WEB\n');
  const dashboardTgz = makeTarball(dir, 'dash', 'index.html', 'new app');
  const landingTgz = makeTarball(dir, 'land', 'en.html', 'new landing');
  if (brokenArchive) writeFileSync(landingTgz, readFileSync(landingTgz).subarray(0, 40));
  const stateFile = join(dir, 'state.json');
  writeFileSync(stateFile, JSON.stringify({ calls: [], seen: [], containers: [], images: [], failOn: failOn || null, notUpYet }));
  const script = sitePublishScript(target, { dashboardTgz, landingTgz });
  const res = spawnSync(shell, dropped ? unread(shell, script) : ['-c', script], {
    encoding: 'utf8',
    env: {
      PATH: `${fakeBin(dir)}:${process.env.PATH}`,
      FAKE_DOCKER_STATE: stateFile,
      FAKE_SITE_FILE: join(siteDir, 'Caddyfile'),
    },
  });
  const webCompose = () => (existsSync(join(dir, 'docker-compose.web.yml')) ? readFileSync(join(dir, 'docker-compose.web.yml'), 'utf8') : null);
  return { res, siteDir, state: JSON.parse(readFileSync(stateFile, 'utf8')), webCompose };
}

const CADDY_ARGS = ['--adapter', 'caddyfile', '--config', '/etc/caddy/Caddyfile'];
const read = (...p) => readFileSync(join(...p), 'utf8');

// A build takes 4.2 GB with one processor, and the usual droplet has 2.
for (const shell of SHELLS) {
  test(`${shell}: a server that builds its own image has 4 GB of swap for it, whatever it had`, () => {
    const bin = mkdtempSync(join(SANDBOX, 'swap-bin-'));
    for (const name of ['fallocate', 'mkswap', 'swapon', 'chmod']) {
      writeFileSync(join(bin, name), `#!/bin/sh\necho "${name} $*" >> "$RAN"\n`, { mode: 0o755 });
    }
    for (const [before, files, made] of [
      [[], [], [['swapfile', '4G']]],
      [[['/swapfile', 2097148]], ['swapfile'], [['swapfile-build', '2G']]],
      [[['/swapfile', 2097148], ['/swapfile-build', 2097148]], ['swapfile', 'swapfile-build'], []],
      [[['/dev/vda2', 8388604]], [], []],
    ]) {
      const dir = mkdtempSync(join(SANDBOX, 'swap-'));
      try {
        writeFileSync(join(dir, 'swaps'), ['Filename Type Size Used Priority', ...before.map(([name, kb]) => `${name} file ${kb} 0 -2`)].join('\n') + '\n');
        writeFileSync(join(dir, 'fstab'), 'LABEL=root / ext4 defaults 0 1\n');
        files.forEach((file) => writeFileSync(join(dir, file), ''));
        const script = swapForABuildScript().replaceAll('/proc/swaps', `${dir}/swaps`).replaceAll('/etc/fstab', `${dir}/fstab`).replaceAll('/swapfile', `${dir}/swapfile`);
        execFileSync(shell, ['-c', script], { env: { PATH: `${bin}:/usr/bin:/bin`, RAN: join(dir, 'ran') }, stdio: 'pipe' });
        const ran = existsSync(join(dir, 'ran')) ? readFileSync(join(dir, 'ran'), 'utf8').trim().split('\n') : [];
        assert.deepEqual(ran.filter((line) => line.startsWith('fallocate')), made.map(([name, size]) => `fallocate -l ${size} ${dir}/${name}`), JSON.stringify(before));
        assert.deepEqual(ran.filter((line) => line.startsWith('swapon')), made.map(([name]) => `swapon ${dir}/${name}`));
        assert.equal(readFileSync(join(dir, 'fstab'), 'utf8'), 'LABEL=root / ext4 defaults 0 1\n' + made.map(([name]) => `${dir}/${name} none swap sw 0 0\n`).join(''));
      } finally {
        rmSync(dir, { recursive: true, force: true });
      }
    }
  });
}

for (const shell of SHELLS) {
  test(`${shell}: publish validates, then reloads, then swaps static files`, () => {
    const { res, siteDir, state } = siteFixture('ok', shell, { previous: 'OLD SITE\n' });
    assert.equal(res.status, 0, res.stderr);
    assert.deepEqual(state.calls, [
      ['exec', 'edge-caddy-1', 'caddy', 'validate', ...CADDY_ARGS],
      ['exec', 'edge-caddy-1', 'caddy', 'reload', ...CADDY_ARGS],
    ]);
    assert.deepEqual(state.seen.map(({ verb, siteFile }) => ({ verb, siteFile })), [
      { verb: 'validate', siteFile: 'NEW SITE\n' },
      { verb: 'reload', siteFile: 'NEW SITE\n' },
    ]);
    assert.equal(read(siteDir, 'Caddyfile'), 'NEW SITE\n');
    assert.equal(read(siteDir, 'Caddyfile.prev'), 'OLD SITE\n');
    assert.deepEqual(readdirSync(join(siteDir, 'app')), ['index.html']);
    assert.deepEqual(readdirSync(join(siteDir, 'landing')), ['en.html']);
    assert.equal(read(siteDir, 'app', 'index.html'), 'new app');
    assert.equal(read(siteDir, 'landing', 'en.html'), 'new landing');
    assert.deepEqual(readdirSync(siteDir).sort(), ['Caddyfile', 'Caddyfile.prev', 'app', 'landing']);
  });

  test(`${shell}: a failed validation restores the old site and never reloads`, () => {
    const { res, siteDir, state } = siteFixture('badvalidate', shell, { previous: 'OLD SITE\n', failOn: 'validate' });
    assert.equal(res.status, 1);
    assert.deepEqual(state.calls, [['exec', 'edge-caddy-1', 'caddy', 'validate', ...CADDY_ARGS]]);
    assert.equal(read(siteDir, 'Caddyfile'), 'OLD SITE\n');
    assert.equal(existsSync(join(siteDir, 'Caddyfile.prev')), false);
    assert.deepEqual(readdirSync(join(siteDir, 'app')), ['old.html']);
    assert.equal(read(siteDir, 'landing', 'old.html'), 'old landing');
  });

  test(`${shell}: a failed reload restores the old site and keeps its static files`, () => {
    const { res, siteDir, state } = siteFixture('badreload', shell, { previous: 'OLD SITE\n', failOn: 'reload' });
    assert.equal(res.status, 1);
    assert.equal(state.calls.length, 2);
    assert.equal(read(siteDir, 'Caddyfile'), 'OLD SITE\n');
    assert.deepEqual(readdirSync(join(siteDir, 'app')), ['old.html']);
    assert.deepEqual(readdirSync(join(siteDir, 'landing')), ['old.html']);
  });

  test(`${shell}: a first site is whole before Caddy reads it`, () => {
    const { res, state } = siteFixture('first', shell);
    assert.equal(res.status, 0, res.stderr);
    assert.deepEqual(state.seen.map((s) => [s.verb, ...s.site]), [['validate', 'Caddyfile', 'app', 'landing'], ['reload', 'Caddyfile', 'app', 'landing']]);
  });

  test(`${shell}: a failed first publish leaves no site file to break other tenants`, () => {
    const { res, siteDir } = siteFixture('badfirst', shell, { failOn: 'validate' });
    assert.equal(res.status, 1);
    assert.equal(existsSync(join(siteDir, 'Caddyfile')), false);
    assert.equal(existsSync(join(siteDir, 'app')), false);
    assert.equal(existsSync(join(siteDir, 'landing')), false);
  });
}

// ─── The single host's own site ─────────────────────

const verbs = (state) => state.seen.map((s) => s.verb);

for (const shell of SHELLS) {
  test(`${shell}: the single host checks the new Caddyfile, reloads Caddy with it, then swaps the site in`, () => {
    // The file was copied and `up -d` run, which leaves a running Caddy on its old config.
    const { res, siteDir, state } = siteFixture('own-ok', shell, { own: true, previous: 'OLD SITE\n' });
    assert.equal(res.status, 0, res.stderr);
    assert.deepEqual(verbs(state), ['validate', 'up', 'reload']);
    assert.deepEqual([state.seen[0].siteFile, state.seen[2].siteFile], ['NEW SITE\n', 'NEW SITE\n']);
    assert.equal(read(siteDir, 'app', 'index.html'), 'new app');
    assert.equal(read(siteDir, 'landing', 'en.html'), 'new landing');
    assert.deepEqual(readdirSync(siteDir).sort(), ['Caddyfile', 'Caddyfile.prev', 'app', 'landing']);
  });

  test(`${shell}: the single host's first site waits for the Caddy it has just started`, () => {
    const { res, siteDir, state } = siteFixture('own-first', shell, { own: true, notUpYet: 3 });
    assert.equal(res.status, 0, res.stderr);
    assert.deepEqual(verbs(state), ['validate', 'up', 'reload', 'reload', 'reload', 'reload']);
    assert.equal(read(siteDir, 'app', 'index.html'), 'new app');
  });

  test(`${shell}: the single host's first site is whole before its Caddy is started on it, and nothing else is started`, () => {
    for (const upgraded of [true, false]) {
      const { res, siteDir, state, webCompose } = siteFixture('own-whole', shell, { own: true, upgraded });
      assert.equal(res.status, 0, res.stderr);
      assert.deepEqual(state.seen[1].what, ['-d', '--no-deps', 'web']);
      assert.deepEqual(state.seen.map((s) => [s.verb, ...s.site]), ['validate', 'up', 'reload'].map((verb) => [verb, 'Caddyfile', 'app', 'landing']));
      assert.deepEqual([state.seen[1].webCompose, webCompose()], ['NEW WEB\n', 'NEW WEB\n']);
      assert.equal(read(siteDir, 'app', 'index.html'), 'new app');
    }
  });

  test(`${shell}: a first site that fails leaves the single host with the Caddy and the folders from before`, () => {
    for (const failOn of ['up', 'reload', 'validate']) {
      const { res, siteDir, state, webCompose } = siteFixture(`own-undo-${failOn}`, shell, { own: true, upgraded: true, failOn });
      assert.equal(res.status, 1, failOn);
      // Its container was replaced, so the one from before is made again; a Caddy nobody touched is left alone.
      const ups = state.seen.filter((s) => s.verb === 'up').map((s) => s.webCompose);
      assert.deepEqual(ups, failOn === 'validate' ? [] : ['NEW WEB\n', 'OLD WEB\n'], failOn);
      assert.equal(webCompose(), 'OLD WEB\n', failOn);
      assert.deepEqual(readdirSync(siteDir), [], failOn);
    }
  });

  test(`${shell}: a connection that drops while Caddy is made anew leaves the one from before running`, () => {
    const { siteDir, state, webCompose } = siteFixture('own-dropped', shell, { own: true, upgraded: true, dropped: true });
    assert.deepEqual(state.web, { compose: 'OLD WEB\n', state: 'running' });
    assert.deepEqual([readdirSync(siteDir), webCompose()], [[], 'OLD WEB\n']);
  });

  test(`${shell}: a first site that fails on a new server leaves no Caddy there`, () => {
    const { res, siteDir, state, webCompose } = siteFixture('own-none', shell, { own: true, failOn: 'reload' });
    assert.equal(res.status, 1);
    assert.deepEqual(state.seen.at(-1), { verb: 'rm', what: ['-sf', 'web'] });
    assert.deepEqual([readdirSync(siteDir), webCompose()], [[], null]);
  });

  test(`${shell}: a Caddyfile Caddy refuses leaves the single host's site as it was`, () => {
    const { res, siteDir, state } = siteFixture('own-bad', shell, { own: true, previous: 'OLD SITE\n', failOn: 'validate' });
    assert.equal(res.status, 1);
    assert.deepEqual(verbs(state), ['validate']);
    assert.equal(read(siteDir, 'Caddyfile'), 'OLD SITE\n');
    assert.deepEqual(readdirSync(join(siteDir, 'app')), ['old.html']);
  });

  test(`${shell}: a Caddy that never takes the new config leaves the single host's site as it was`, () => {
    const { res, siteDir, state } = siteFixture('own-stuck', shell, { own: true, previous: 'OLD SITE\n', failOn: 'reload' });
    assert.equal(res.status, 1);
    assert.equal(verbs(state).filter((v) => v === 'reload').length, 10);
    assert.equal(read(siteDir, 'Caddyfile'), 'OLD SITE\n');
    assert.deepEqual(readdirSync(join(siteDir, 'landing')), ['old.html']);
  });

  test(`${shell}: an archive that arrives broken leaves the single host's site as it was`, () => {
    // The live site was emptied before the archive was unpacked over it.
    const { res, siteDir, state } = siteFixture('own-broken', shell, { own: true, previous: 'OLD SITE\n', brokenArchive: true });
    assert.notEqual(res.status, 0);
    assert.deepEqual(verbs(state), []);
    assert.equal(read(siteDir, 'Caddyfile'), 'OLD SITE\n');
    assert.deepEqual([readdirSync(join(siteDir, 'app')), readdirSync(join(siteDir, 'landing'))], [['old.html'], ['old.html']]);
  });
}

// ─── The dump before a new version migrates, and the start of that version ───

const DUMP = dumpName(Date.parse('2026-01-15T12:00:00.000Z'));
const SINGLE = 'docker compose --env-file .env -f docker-compose.prod.yml';

/**
 * A stack's folder on a server, with a docker that has its database, and litegen running. Files ending in / are folders.
 * `crontab` is what root's own has, and `freeKb` the room that is left on its disk.
 */
function serverFixture(label, files = {}, { volumes = ['litegen_litegen_assets', 'litegen_litegen_db'], failOn = null, registry = [], crontab = null, freeKb = null } = {}) {
  const dir = mkdtempSync(join(SANDBOX, `${label}-`));
  const remoteDir = join(dir, 'stack');
  const stack = { remoteDir, project: 'litegen', compose: SINGLE };
  mkdirSync(remoteDir);
  for (const [name, body] of Object.entries({ 'backup.sh': databaseBackupScript(stack), ...files })) {
    mkdirSync(name.endsWith('/') ? join(remoteDir, name) : dirname(join(remoteDir, name)), { recursive: true });
    if (!name.endsWith('/')) writeFileSync(join(remoteDir, name), body);
  }
  const stateFile = join(dir, 'state.json');
  const containers = [{ id: 'before', image: 'example/litegen:old', service: 'litegen', state: 'running' }];
  writeFileSync(stateFile, JSON.stringify({ calls: [], seen: [], containers, images: [], volumes, failOn, registry }));
  const bin = fakeBin(dir);
  // Where the crontab line sends what the script says.
  writeFileSync(join(bin, 'logger'), `#!/bin/sh\ncat >> "${dir}/journal"\n`);
  chmodSync(join(bin, 'logger'), 0o755);
  const cronDir = join(dir, 'cron.d');
  mkdirSync(cronDir);
  writeFileSync(join(bin, 'crontab'), crontab === null ? "#!/bin/sh\necho 'no crontab for root' >&2\nexit 1\n" : `#!/bin/sh\ncat <<'END'\n${crontab.replaceAll('/opt/litegen', remoteDir)}\nEND\n`);
  chmodSync(join(bin, 'crontab'), 0o755);
  if (freeKb !== null) {
    writeFileSync(join(bin, 'df'), `#!/bin/sh\nprintf 'Filesystem 1024-blocks Used Available Capacity Mounted on\\n/dev/vda1 50000000 0 ${freeKb} 99%% /\\n'\n`);
    chmodSync(join(bin, 'df'), 0o755);
  }
  const here = (name) => join(remoteDir, name);
  const run = (shell, args) => {
    // `sh` is the shell under test too, for the script that one of these runs.
    rmSync(join(bin, 'sh'), { force: true });
    symlinkSync(shell, join(bin, 'sh'));
    return spawnSync(shell, args, { encoding: 'utf8', env: { PATH: `${bin}:${process.env.PATH}`, FAKE_DOCKER_STATE: stateFile } });
  };
  return {
    stack,
    run: (shell, script) => run(shell, ['-c', script.replaceAll('/etc/cron.d', cronDir)]),
    cronDir,
    runUnread: (shell, script) => run(shell, unread(shell, script)),
    state: () => JSON.parse(readFileSync(stateFile, 'utf8')),
    said: () => readFileSync(join(dir, 'journal'), 'utf8'),
    list: (name = '.') => (existsSync(here(name)) ? readdirSync(here(name)).sort() : null),
    text: (name) => (existsSync(here(name)) ? readFileSync(here(name), 'utf8') : null),
    mode: (name) => (statSync(here(name)).mode & 0o777).toString(8),
  };
}

// A server from before litegen.env: everything was in .env, unquoted.
const OLD_FILES = { 'docker-compose.prod.yml': 'the old compose file\n', '.env': 'LITEGEN_IMAGE=example/litegen:old\nLITEGEN__MODE=hosted\n' };
const NEW_FILES = { 'docker-compose.prod.yml': 'the new compose file\n', '.env': "LITEGEN_IMAGE='example/litegen:new'\n", 'litegen.env': "LITEGEN__MODE='hosted'\n" };
const waiting = (files) => Object.fromEntries(Object.entries(files).map(([name, body]) => [`next/${name}`, body]));
const RUNBOOK = readFileSync(join(REPO, 'docs', 'RUNBOOK.md'), 'utf8');
const day = (n) => `202512${String(n).padStart(2, '0')}T080000Z`;

for (const shell of SHELLS) {
  test(`${shell}: the backup is a dump only root can read, by the name the deploy gives it`, () => {
    const server = serverFixture('backup-ok', OLD_FILES);
    const res = server.run(shell, backupCommand(server.stack, DUMP));
    assert.equal(res.status, 0, res.stderr);
    assert.deepEqual(server.list('backups'), ['litegen-20260115T120000Z.dump']);
    assert.equal(server.text(`backups/${DUMP}.dump`), 'dump of -U litegen -d litegen -Fc');
    assert.deepEqual([server.mode(`backups/${DUMP}.dump`), server.mode('backups')], ['600', '700']);
    assert.match(res.stdout, /Backed the database up to .*litegen-20260115T120000Z\.dump/);
  });

  test(`${shell}: every night cron takes a dump on a server that has had one deploy, and leaves nothing when it can't`, () => {
    const nightly = (server) => {
      const res = server.run(shell, nightlyBackupScript(server.stack, true));
      assert.equal(res.status, 0, res.stderr);
      // Cron passes over a file that others may write in, one whose name has a dot, and a last line without an end.
      assert.deepEqual(readdirSync(server.cronDir), ['litegen-backup']);
      const file = join(server.cronDir, 'litegen-backup');
      assert.equal(statSync(file).mode & 0o022, 0);
      const [, line] = /^0 3 \* \* \* root (.*)\n$/m.exec(readFileSync(file, 'utf8'));
      return server.run(shell, line);
    };
    const server = serverFixture('cron-ok', OLD_FILES);
    nightly(server);
    assert.equal(server.list('backups')?.length, 1);
    assert.match(server.list('backups')[0], /^nightly-\d{8}T\d{6}Z\.dump$/);
    assert.match(server.said(), /Backed the database up to .*nightly-/);
    const failing = serverFixture('cron-fail', { ...OLD_FILES, 'backups/': '' }, { failOn: 'pg_dump' });
    nightly(failing);
    assert.deepEqual(failing.list('backups'), []);
    assert.match(failing.said(), /pg_dump: error/);
  });

  test(`${shell}: a server whose own crontab makes the nightly dump already gets no second one`, () => {
    // The line that the guide had people type before the deploy did it.
    const server = serverFixture('cron-own', OLD_FILES, { crontab: '0 3 * * * sh /opt/litegen/backup.sh 2>&1 | logger -t litegen-backup' });
    const res = server.run(shell, nightlyBackupScript(server.stack, true));
    assert.deepEqual([res.status, readdirSync(server.cronDir)], [0, []]);
    assert.match(res.stdout, /root's crontab/);
    // One that is for something else, or taken out with a #, is no such line.
    const other = serverFixture('cron-other', OLD_FILES, { crontab: '# 0 3 * * * sh /opt/litegen/backup.sh\n5 4 * * * sh /opt/other/backup.sh' });
    other.run(shell, nightlyBackupScript(other.stack, true));
    assert.deepEqual(readdirSync(other.cronDir), ['litegen-backup']);
  });

  test(`${shell}: the nightly dump can be switched off, and a server without cron is told that it has none`, () => {
    const server = serverFixture('cron-off', OLD_FILES);
    server.run(shell, nightlyBackupScript(server.stack, true));
    const off = server.run(shell, nightlyBackupScript(server.stack, false));
    assert.deepEqual([off.status, readdirSync(server.cronDir)], [0, []]);
    assert.match(off.stdout, /LITEGEN_NIGHTLY_BACKUP/);
    rmSync(server.cronDir, { recursive: true });
    const without = server.run(shell, nightlyBackupScript(server.stack, true));
    assert.equal(without.status, 0, without.stderr);
    assert.match(without.stdout, /no cron/);
  });

  test(`${shell}: a dump that would fill the disk isn't begun, and the ones there stay`, () => {
    const last = `backups/nightly-${day(10)}.dump`;
    const files = { ...OLD_FILES, [last]: 'x'.repeat(4096) };
    const full = serverFixture('backup-full', files, { freeKb: 5 });
    const res = full.run(shell, backupCommand(full.stack, DUMP));
    assert.notEqual(res.status, 0);
    assert.match(res.stderr, /^Not enough room for a backup: \S+\/backups has 0 MB free, and the last one took 1 MB\. docs\/RUNBOOK\.md, "The disk is full"\.$/m);
    assert.deepEqual([full.list('backups'), full.state().calls.some((call) => call.includes('pg_dump'))], [[`nightly-${day(10)}.dump`], false]);
    const roomy = serverFixture('backup-roomy', files, { freeKb: 6 });
    assert.equal(roomy.run(shell, backupCommand(roomy.stack, DUMP)).status, 0);
  });

  test(`${shell}: a server with no database yet has nothing to back up`, () => {
    const server = serverFixture('backup-first', waiting(NEW_FILES), { volumes: ['litegen_litegen_db_old', 'other_litegen_db'] });
    const res = server.run(shell, backupCommand(server.stack, DUMP));
    assert.equal(res.status, 0, res.stderr);
    assert.equal(server.list('backups'), null);
    assert.match(res.stdout, /No database here yet/);
  });

  test(`${shell}: a dump that fails, or a docker that doesn't answer, fails the backup and leaves no file`, () => {
    const failed = serverFixture('backup-fail', OLD_FILES, { failOn: 'pg_dump' });
    assert.notEqual(failed.run(shell, backupCommand(failed.stack, DUMP)).status, 0);
    assert.deepEqual(failed.list('backups'), []);
    // It must not pass for a server with no database.
    const silent = serverFixture('backup-nodocker', OLD_FILES, { failOn: 'volume' });
    const res = silent.run(shell, backupCommand(silent.stack, DUMP));
    assert.notEqual(res.status, 0);
    assert.equal(res.stdout, '');
  });

  test(`${shell}: the ten newest dumps of each kind are kept, a deploy's with the files beside it`, () => {
    const names = (kind) => Array.from({ length: 12 }, (_, i) => `${kind}-${day(i + 10)}`);
    const files = { ...OLD_FILES, 'backups/by-hand.dump': 'mine' };
    for (const name of names('nightly')) files[`backups/${name}.dump`] = 'an earlier dump';
    for (const name of names('litegen')) Object.assign(files, { [`backups/${name}.dump`]: 'an earlier dump', [`backups/${name}.files/.env`]: 'the files of then' });
    const server = serverFixture('backup-keep', files);
    const kinds = () => ['litegen', 'nightly', 'by-hand'].map((kind) => server.list('backups').filter((f) => f.startsWith(kind)));
    const [litegen, nightly] = kinds();
    assert.equal(server.run(shell, `sh ${server.stack.remoteDir}/backup.sh`).status, 0);
    // A nightly one takes the place of nightly ones alone.
    assert.deepEqual(kinds()[0], litegen);
    assert.deepEqual(kinds()[1].slice(0, -1), nightly.slice(3));
    assert.equal(server.run(shell, backupCommand(server.stack, DUMP)).status, 0);
    assert.deepEqual(kinds()[0], [...names('litegen').slice(3).flatMap((name) => [`${name}.dump`, `${name}.files`]), `${DUMP}.dump`]);
    assert.equal(kinds()[1].length, 10);
    assert.deepEqual(kinds()[2], ['by-hand.dump']);
  });

  test(`${shell}: a server whose files are gone, its database left, is backed up with the new ones`, () => {
    const server = serverFixture('backup-moved', waiting(NEW_FILES));
    const res = server.run(shell, backupCommand(server.stack, DUMP));
    assert.equal(res.status, 0, res.stderr);
    assert.equal(server.text('.env'), NEW_FILES['.env']);
    assert.deepEqual(server.list('backups'), [`${DUMP}.dump`]);
    // Its own are never touched by the backup.
    const own = serverFixture('backup-own', { ...OLD_FILES, ...waiting(NEW_FILES) });
    assert.equal(own.run(shell, backupCommand(own.stack, DUMP)).status, 0);
    for (const [name, body] of Object.entries(OLD_FILES)) assert.equal(own.text(name), body, name);
    assert.equal(own.text('litegen.env'), null);
  });
}

const start = (server) => startScript(server.stack, Object.keys(NEW_FILES), DUMP);
const upgrade = (label, options) => serverFixture(label, { ...OLD_FILES, ...waiting(NEW_FILES), [`backups/${DUMP}.dump`]: 'the dump' }, options);
const ups = (server) => server.state().seen.filter((s) => s.verb === 'up').map((s) => s.image);
const running = (server) => server.state().containers.map((c) => `${c.image} ${c.state}`);

for (const shell of SHELLS) {
  test(`${shell}: the new version starts with its files, and the ones they replace are kept beside the dump`, () => {
    const server = upgrade('start-ok');
    const res = server.run(shell, start(server));
    assert.equal(res.status, 0, res.stderr);
    for (const [name, body] of Object.entries(NEW_FILES)) assert.equal(server.text(name), body, name);
    assert.deepEqual(ups(server), ['example/litegen:new']);
    const kept = `backups/${DUMP}.files`;
    assert.deepEqual(server.list(kept), Object.keys(OLD_FILES).sort());
    for (const [name, body] of Object.entries(OLD_FILES)) assert.equal(server.text(`${kept}/${name}`), body, name);
    assert.deepEqual([server.mode(kept), server.list('next')], ['700', null]);
  });

  test(`${shell}: a start that fails before the new version has run leaves the server with its files and its version`, () => {
    for (const failOn of ['up', 'up-created']) {
      const server = upgrade(`start-${failOn}`, { failOn });
      const res = server.run(shell, start(server));
      assert.notEqual(res.status, 0, failOn);
      for (const [name, body] of Object.entries(OLD_FILES)) assert.equal(server.text(name), body, `${failOn}: ${name}`);
      assert.equal(server.text('litegen.env'), null, failOn);
      // It has replaced nothing, so there is nothing beside its dump to go back to.
      assert.deepEqual(server.list('backups'), [`${DUMP}.dump`], failOn);
      // Compose had taken the old container away in the second case: it is made again.
      assert.deepEqual(ups(server), ['example/litegen:new', ...(failOn === 'up' ? [] : ['example/litegen:old'])]);
      assert.deepEqual(running(server), ['example/litegen:old running'], failOn);
      assert.match(res.stderr, /new version was not started/, failOn);
    }
  });

  test(`${shell}: a connection that drops while the new version is being started leaves the server with its files and its version`, () => {
    const server = upgrade('start-dropped');
    server.runUnread(shell, start(server));
    assert.deepEqual(running(server), ['example/litegen:old running']);
    for (const [name, body] of Object.entries(OLD_FILES)) assert.equal(server.text(name), body, name);
    assert.equal(server.text('litegen.env'), null);
  });

  test(`${shell}: once the new version has run, its files stay: it may have migrated the database`, () => {
    const server = upgrade('start-ran', { failOn: 'up-ran' });
    const res = server.run(shell, start(server));
    assert.notEqual(res.status, 0);
    for (const [name, body] of Object.entries(NEW_FILES)) assert.equal(server.text(name), body, name);
    assert.deepEqual(running(server), ['example/litegen:new running']);
    assert.match(res.stderr, /Rolling a deploy back/);
    assert.deepEqual(server.list(`backups/${DUMP}.files`), Object.keys(OLD_FILES).sort());
  });

  test(`${shell}: the first deploy of a server keeps nothing, as there is nothing to go back to`, () => {
    const server = serverFixture('start-first', waiting(NEW_FILES), { volumes: [] });
    for (const script of [backupCommand(server.stack, DUMP), start(server)]) assert.equal(server.run(shell, script).status, 0);
    for (const [name, body] of Object.entries(NEW_FILES)) assert.equal(server.text(name), body, name);
    assert.deepEqual([server.list('backups'), server.list('next')], [[], null]);
  });

  test(`${shell}: the runbook's rollback puts back the dump and the files beside it, once it has their image`, () => {
    const [section] = /\n## Rolling a deploy back\n[\s\S]*?\n---\n/.exec(RUNBOOK);
    const commands = [...section.matchAll(/^( *)```bash\n([\s\S]*?)^ *```$/gm)].map(([, indent, body]) => body.replaceAll(new RegExp(`^${indent}`, 'gm'), ''));
    const server = upgrade('rollback', { registry: ['example/litegen:old'] });
    for (const script of [backupCommand(server.stack, DUMP), start(server)]) assert.equal(server.run(shell, script).status, 0);
    assert.deepEqual(running(server), ['example/litegen:new running']);
    const deployed = server.state();
    // One of them is for the operator's own machine.
    const res = server.run(shell, commands.filter((c) => !c.includes('ssh ')).join('').replaceAll('/opt/litegen', server.stack.remoteDir).replaceAll('litegen-<time>', DUMP));
    assert.equal(res.status, 0, res.stderr);
    for (const [name, body] of Object.entries(OLD_FILES)) assert.equal(server.text(name), body, name);
    assert.deepEqual(running(server), ['example/litegen:old running']);
    const { calls, seen } = server.state();
    assert.equal(seen.find((s) => s.verb === 'pg_restore').dump, server.text(`backups/${DUMP}.dump`));
    // Both before the database is replaced: the image is fetched, and what the database holds is kept.
    const done = calls.slice(deployed.calls.length).flatMap((call) => call.filter((word) => ['pull', 'pg_dump', 'dropdb'].includes(word)));
    assert.deepEqual(done, ['pull', 'pg_dump', 'dropdb']);
    assert.equal(server.list('backups').filter((name) => /^before-.*\.dump$/.test(name)).length, 1);
  });

  test(`${shell}: after a deploy that was run again, the runbook's list has the version that worked beside the first of them`, () => {
    const [section] = /\n## Rolling a deploy back\n[\s\S]*?\n---\n/.exec(RUNBOOK);
    const list = /^ *(grep -H .*)$/m.exec(section)[1];
    const again = dumpName(Date.parse('2026-01-15T12:10:00.000Z'));
    const server = upgrade('again', { registry: ['example/litegen:old'] });
    assert.equal(server.run(shell, start(server)).status, 0);
    for (const [name, body] of Object.entries(waiting(NEW_FILES))) {
      mkdirSync(dirname(join(server.stack.remoteDir, name)), { recursive: true });
      writeFileSync(join(server.stack.remoteDir, name), body);
    }
    for (const script of [backupCommand(server.stack, again), startScript(server.stack, Object.keys(NEW_FILES), again)]) assert.equal(server.run(shell, script).status, 0);
    const shown = server.run(shell, `cd ${server.stack.remoteDir}\n${list}\n`).stdout.trim().split('\n').map((line) => line.replaceAll("'", ''));
    assert.deepEqual(shown, [
      `backups/${DUMP}.files/.env:LITEGEN_IMAGE=example/litegen:old`, `backups/${again}.files/.env:LITEGEN_IMAGE=example/litegen:new`, '.env:LITEGEN_IMAGE=example/litegen:new',
    ]);
  });

  test(`${shell}: what a server runs with is asked of Compose, over its own files`, () => {
    const server = serverFixture('settings', { '.env': 'POSTGRES_PASSWORD=pw\n' });
    assert.equal(server.run(shell, stackSettingsCommand(server.stack)).stdout, '{"env":"POSTGRES_PASSWORD=pw\\n"}');
    const gone = serverFixture('settings-gone');
    const res = gone.run(shell, stackSettingsCommand(gone.stack));
    assert.deepEqual([res.status, res.stdout], [0, '']);
  });
}

const REPO_NAME = 'ghcr.io/example-owner/litegen';
const OLD = '2026-01-01T00:00:00.123456789Z';
const NEW = '2026-01-14T00:00:00.123456789Z';

// `imageRepo`: a shared host's, where the clean-up keeps to one repository. Without it, a server of its own.
function cleanupRun(shell, imageRepo) {
  const dir = mkdtempSync(join(SANDBOX, 'cleanup-'));
  const img = (id, created, tags, digests = []) => ({ id: `sha256:${id}`, created, tags, digests });
  const initial = {
    calls: [],
    seen: [],
    failOn: null,
    containers: [
      { id: 'c-running-other-stack', image: 'sha256:inuse' },
      { id: 'c-stopped', image: 'sha256:stopped' },
      { id: 'c-unrelated', image: 'sha256:foreign' },
    ],
    images: [
      img('stale', OLD, [`${REPO_NAME}:stale`], [`${REPO_NAME}@sha256:d1`]),
      img('inuse', OLD, [`${REPO_NAME}:inuse`, `${REPO_NAME}:latest`]),
      img('stopped', OLD, [`${REPO_NAME}:stopped`]),
      img('replaced', OLD, [`${REPO_NAME}:replaced`]),
      img('replaced-elsewhere', OLD, [`${REPO_NAME}:replaced-elsewhere`]),
      img('fresh', NEW, [`${REPO_NAME}:fresh`]),
      img('cotagged', OLD, [`${REPO_NAME}:cotagged`, 'other/app:keep']),
      img('foreign', OLD, ['postgres:16-alpine']),
      img('foreignold', OLD, ['other/app:old']),
      img('prefix', OLD, [`${REPO_NAME}-extra:old`]),
      img('nameless', OLD, []),
    ],
  };
  // What two stacks' deploys have replaced: one image that is gone, and one written as an older deploy wrote it.
  const files = {
    'example-stack/backups/litegen-20260110T080000Z.files/.env': `LITEGEN_IMAGE='${REPO_NAME}:gone'\nPOSTGRES_PASSWORD='pw'\n`,
    'example-stack/backups/litegen-20260115T080000Z.files/.env': `LITEGEN_IMAGE='${REPO_NAME}:replaced'\nPOSTGRES_PASSWORD='pw'\n`,
    'other-stack/backups/litegen-20260115T080000Z.files/.env': `LITEGEN_IMAGE=${REPO_NAME}:replaced-elsewhere\nPOSTGRES_PASSWORD=pw\n`,
  };
  for (const [name, body] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, 'opt', name)), { recursive: true });
    writeFileSync(join(dir, 'opt', name), body);
  }
  const stateFile = join(dir, 'state.json');
  writeFileSync(stateFile, JSON.stringify(initial));
  const stack = { remoteDir: join(dir, 'opt', 'example-stack'), ...(imageRepo ? { imageRepo } : {}) };
  const res = spawnSync(shell, ['-c', imageCleanupCommand(stack, Date.parse('2026-01-15T12:00:00.000Z'))], {
    encoding: 'utf8',
    env: { PATH: `${fakeBin(dir)}:${process.env.PATH}`, FAKE_DOCKER_STATE: stateFile },
  });
  const state = JSON.parse(readFileSync(stateFile, 'utf8'));
  return { res, state, left: Object.fromEntries(state.images.map((i) => [i.id.replace('sha256:', ''), [...i.tags, ...i.digests]])) };
}

// In use, less than a week old, or replaced by a deploy that can be gone back on.
const NEEDED = {
  inuse: [`${REPO_NAME}:inuse`, `${REPO_NAME}:latest`],
  stopped: [`${REPO_NAME}:stopped`],
  replaced: [`${REPO_NAME}:replaced`],
  'replaced-elsewhere': [`${REPO_NAME}:replaced-elsewhere`],
  fresh: [`${REPO_NAME}:fresh`],
  foreign: ['postgres:16-alpine'],
};

for (const shell of SHELLS) {
  test(`${shell}: cleanup removes only this repository's old images that nothing needs`, () => {
    const { res, state, left } = cleanupRun(shell, REPO_NAME);
    assert.equal(res.status, 0, res.stderr);
    assert.deepEqual(left, {
      ...NEEDED,
      cotagged: ['other/app:keep'],
      foreignold: ['other/app:old'],
      prefix: [`${REPO_NAME}-extra:old`],
      nameless: [],
    });
    const removals = state.calls.filter((c) => c[0] === 'image' && c[1] === 'rm').map((c) => c.slice(2));
    assert.deepEqual(removals.flat().sort(), [
      `${REPO_NAME}:cotagged`,
      `${REPO_NAME}:stale`,
      `${REPO_NAME}@sha256:d1`,
    ]);
  });

  test(`${shell}: on a server of its own the cleanup takes every repository's, and still none that going back needs`, () => {
    const { res, left } = cleanupRun(shell);
    assert.equal(res.status, 0, res.stderr);
    assert.deepEqual(left, NEEDED);
  });
}
