'use strict';

const { posix } = require('path');

/**
 * The remote scripts and file bodies deploy.js sends. Everything here is a pure
 * function that returns one, so deploy.js stays the only thing that talks to the
 * server, and the tests can run the scripts for real.
 *
 * Most of it is shared-host mode: several isolated LiteGen stacks on one server
 * behind one "edge" Caddy that imports /sites/<name>/Caddyfile for each tenant.
 * LITEGEN_SHARED_STACK=<stack> in the deploy env file switches it on. Without it,
 * a server runs one stack with a Caddy of its own (`ownSite`).
 */

// A stack name becomes a directory, a compose project and a DNS label
// (`<stack>-api`), so it takes the strictest of the three rule sets.
const STACK_RE = /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/;
const STACK_MAX = 59; // leaves room for "-api" inside a 63-character DNS label
// /opt/edge and /opt/sites belong to the host. /opt/litegen is the single-host
// layout, and adopting it would make a shared deploy take over those containers.
const RESERVED_STACKS = new Set(['edge', 'sites', 'litegen']);
const ENV_NAME_RE = /^[A-Z_][A-Z0-9_]*$/;
const IMAGE_REPO_RE = /^[a-z0-9][a-z0-9._/-]*$/;

const EDGE_CONTAINER = 'edge-caddy-1';
const EDGE_CONFIG = '/etc/caddy/Caddyfile';
const IMAGE_MAX_AGE_MS = 168 * 60 * 60 * 1000; // the 7 days single-host mode prunes at
const BACKUPS_KEPT = 10;

function resolveSharedConfig(env) {
  const stack = (env.LITEGEN_SHARED_STACK || '').trim();
  if (!stack) return null;
  if (!STACK_RE.test(stack) || stack.length > STACK_MAX) {
    throw new Error(
      `LITEGEN_SHARED_STACK="${stack}" is not a valid stack name: use lowercase letters, ` +
        `digits and inner hyphens, at most ${STACK_MAX} characters.`,
    );
  }
  if (RESERVED_STACKS.has(stack)) {
    throw new Error(`LITEGEN_SHARED_STACK="${stack}" is reserved: /opt/${stack} is not a stack directory.`);
  }
  const dnsTokenEnv = (env.LITEGEN_SHARED_DNS_TOKEN_ENV || '').trim() || null;
  if (dnsTokenEnv && !ENV_NAME_RE.test(dnsTokenEnv)) {
    throw new Error(`LITEGEN_SHARED_DNS_TOKEN_ENV="${dnsTokenEnv}" is not an environment variable name.`);
  }
  return {
    stack,
    remoteDir: `/opt/${stack}`,
    siteDir: `/opt/sites/${stack}`,
    edgeSiteDir: `/sites/${stack}`,
    apiAlias: `${stack}-api`,
    dnsTokenEnv,
  };
}

function composeCommand(shared) {
  return `docker compose -p ${shared.stack} --env-file .env -f docker-compose.prod.yml -f docker-compose.shared.yml`;
}

// `ports: !reset []` needs a recent Compose, and an older one could ignore the tag
// and keep the base file's 4000:4000. So the merged config is checked before `up`.
// --no-interpolate keeps the secrets in .env out of the rendered config.
function noPublishedPortsCheck(shared) {
  return [
    `cd ${shared.remoteDir}/next`,
    `cfg=$(${composeCommand(shared)} config --no-interpolate --format json) || exit 1`,
    `case "$cfg" in *'"published"'*) echo 'shared stack ${shared.stack} would publish a host port; refusing to start it' >&2; exit 1;; esac`,
  ].join('\n');
}

// No port is published, so the probe runs inside the container (the image ships wget).
function healthCommand(shared) {
  return `cd ${shared.remoteDir} && ${composeCommand(shared)} exec -T litegen wget -qO- http://127.0.0.1:4000/health/live >/dev/null`;
}

/**
 * An env file for Compose. It reads a value in single quotes as it stands. One that
 * can't stand between them goes bare, where Compose would change a $ or a #, a quote
 * at the start and a blank at either end. What can't be written either way is refused.
 */
function envFileBody(settings) {
  return Object.entries(settings).map(([key, value]) => {
    if (!/['\r\n]|\\$/.test(value)) return `${key}='${value}'\n`;
    if (!/[$#\r\n]|^["'\s]|\s$/.test(value)) return `${key}=${value}\n`;
    throw new Error(`${key} has a single quote, a line break or a backslash at its end, which the server's env file can't carry. Choose another value.`);
  }).join('');
}

/** What Compose makes of the files a stack runs with, as JSON. Nothing when they are gone. */
function stackSettingsCommand({ remoteDir, compose }) {
  return `if [ -f ${remoteDir}/.env ]; then cd ${remoteDir} && ${compose} config --format json; fi`;
}

// A signal ends a script through its EXIT trap, which dash would skip.
const SIGNALS = ["trap 'exit 129' HUP", "trap 'exit 130' INT", "trap 'exit 143' TERM"];

// For what puts a server back. Compose ends at the next line it writes once the
// connection is gone, so its output is held, and shown only when it has failed.
const held = (command) => `said=$(${command} 2>&1) || echo "$said" >&2`;

/** The name of a deploy's dump. The files that deploy replaced are beside it, in <name>.files. */
const dumpName = (nowMs) => `litegen-${new Date(nowMs).toISOString().slice(0, 19).replace(/[-:]/g, '')}Z`;

/**
 * backup.sh, which dumps the stack's database. A deploy runs it before the new version
 * migrates the database: an older version refuses to start on a migrated one, so this
 * dump is the only way back. Cron can run it between deploys.
 *
 * It fails, with no file left that could pass for a dump, unless it got the whole dump
 * or the server has no database yet. A dump holds every secret in the database, so only
 * root can read it. The newest of each kind are kept, so that nightly ones never push
 * out those of the deploys.
 */
function databaseBackupScript({ remoteDir, project, compose }) {
  return [
    '#!/bin/sh',
    '# Dumps the database of this stack into backups/. deploy.js wrote this file, and runs it',
    '# at each deploy. Its argument is the name of the dump: without one, as from cron, that',
    `# is nightly-<time>. The ${BACKUPS_KEPT} newest of each kind are kept.`,
    'set -eu',
    'umask 077',
    `cd ${remoteDir}`,
    'name=${1:-nightly-$(date -u +%Y%m%dT%H%M%SZ)}',
    'volumes=$(docker volume ls -q)',
    `if ! printf '%s\\n' "$volumes" | grep -qxF '${project}_litegen_db'; then`,
    "  echo 'No database here yet: nothing to back up.'",
    '  exit 0',
    'fi',
    '# As it stands: a stopped database is started, a running one is left alone.',
    `${compose} up -d --wait --no-recreate db`,
    'mkdir -p backups',
    'chmod 700 backups',
    '# A dump that filled the disk would stop the database too. The last one says how large this may be.',
    'last=$(ls -1t backups/*.dump 2>/dev/null | head -n 1)',
    'if [ -n "$last" ]; then',
    '  size=$(wc -c < "$last")',
    `  free=$(df -Pk backups | awk 'NR == 2 { print $4 }')`,
    '  if [ "$((size * 3 / 2))" -gt "$((free * 1024))" ]; then',
    '    echo "Not enough room for a backup: $PWD/backups has $((free / 1024)) MB free, and the last one took $((size / 1048576 + 1)) MB. docs/RUNBOOK.md, \\"The disk is full\\"." >&2',
    '    exit 1',
    '  fi',
    'fi',
    'dump=backups/$name.dump',
    `trap 'rm -f "$dump.part"' EXIT`,
    ...SIGNALS,
    `${compose} exec -T db pg_dump -U litegen -d litegen -Fc > "$dump.part"`,
    'mv -f "$dump.part" "$dump"',
    'echo "Backed the database up to $PWD/$dump"',
    `ls -1 "backups/\${name%-*}"-*.dump | sort -r | tail -n +${BACKUPS_KEPT + 1} | while read -r old; do`,
    '  rm -rf "$old" "${old%.dump}.files"',
    'done',
    '',
  ].join('\n');
}

/** Run backup.sh for a deploy, over the files the server runs with. One that has none yet takes the new ones. */
function backupCommand({ remoteDir }, dump) {
  return `cd ${remoteDir} && { [ -f .env ] || cp -pR next/. .; } && sh backup.sh ${dump}`;
}

/**
 * Have cron run backup.sh every night, or no longer (`on`). The line has a file of its own, so a deploy can
 * write it anew and take it away again. A server whose root has it in a crontab already, typed there before
 * deploys did this, is left with that one.
 */
function nightlyBackupScript({ remoteDir, project }, on) {
  const file = `/etc/cron.d/${project}-backup`;
  if (!on) return `rm -f ${file}\necho 'No backup every night: LITEGEN_NIGHTLY_BACKUP=off.'`;
  return [
    'set -eu',
    'if [ ! -d /etc/cron.d ]; then',
    `  echo "This server has no cron, so nothing backs the database up every night. sh ${remoteDir}/backup.sh does it."`,
    'elif crontab -l 2>/dev/null | grep -v "^ *#" | grep -qF ' + `'${remoteDir}/backup.sh'; then`,
    `  rm -f ${file}`,
    `  echo "root's crontab backs the database up already."`,
    'else',
    // Read by cron only when nobody but root can write in it.
    '  umask 022',
    `  cat > ${file} <<'CRON'`,
    '# Written by deploy.js: LITEGEN_NIGHTLY_BACKUP=off in its settings file takes it away.',
    'PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin',
    `0 3 * * * root sh ${remoteDir}/backup.sh 2>&1 | logger -t ${project}-backup`,
    'CRON',
    `  echo 'The database is backed up every night at three, into ${remoteDir}/backups. journalctl -t ${project}-backup says how it went.'`,
    'fi',
  ].join('\n');
}

/**
 * Start the new version. Its files wait in next/. Here they take the place of the ones
 * the server runs with, which are kept beside the dump: going back takes both.
 *
 * Whatever fails before the new version has run puts the old files back, so that nothing
 * is kept beside the dump of a deploy that replaced nothing. If Compose had taken the old
 * container away by then, it is made again.
 */
function startScript({ remoteDir, project, compose }, files, dump) {
  return [
    'set -eu',
    'umask 077',
    `cd ${remoteDir}`,
    `files='${files.join(' ')}'`,
    `kept=backups/${dump}.files`,
    'mkdir -p "$kept"',
    'for f in $files; do',
    '  if [ -f "$f" ]; then cp -p "$f" "$kept/$f"; fi',
    'done',
    // litegen's containers that have run. One that wasn't there before is the new version.
    'ran() {',
    `  containers=$(docker ps -a --filter label=com.docker.compose.project=${project} --filter label=com.docker.compose.service=litegen --format '{{.ID}} {{.State}}') || return 1`,
    `  printf '%s\\n' "$containers" | sed '/^$/d;/ created$/d;s/ .*//'`,
    '}',
    'before=$(ran)',
    'started=0',
    'restore() {',
    '  if [ "$started" = 1 ]; then return 0; fi',
    '  if ran | grep -qvxF "$before"; then',
    `    echo 'The new version has run, so its files stay: docs/RUNBOOK.md, "Rolling a deploy back".' >&2`,
    '    return 0',
    '  fi',
    '  for f in $files; do',
    '    if [ -f "$kept/$f" ]; then mv -f "$kept/$f" "$f"; else rm -f "$f"; fi',
    '  done',
    '  rm -rf "$kept"',
    `  if [ "$(ran)" != "$before" ]; then ${held(`${compose} up -d`)}; fi`,
    "  echo 'The new version was not started, and the files from before are back.' >&2",
    '}',
    // Armed only now: with a file missing in "$kept", it would delete that file.
    'trap restore EXIT',
    ...SIGNALS,
    'for f in $files; do mv -f "next/$f" "$f"; done',
    `${compose} up -d`,
    'started=1',
    'rm -rf next',
    // Without a dump there is nothing to go back to.
    `if [ ! -f backups/${dump}.dump ]; then rm -rf "$kept"; fi`,
  ].join('\n');
}

/**
 * Remove images older than 7 days that nothing needs: on a shared host this
 * repository's, on a server of its own (no `imageRepo`) every repository's.
 *
 * Needed are the images of all containers, and those that the files kept beside a dump
 * name, which going back starts. Both are looked up for EVERY stack here, because
 * `docker image rm <tag>` on an image with a second tag only untags it, even under a
 * running container, and the stacks share this repository.
 *
 * Not `docker image prune`: it has no repository filter, and would take the images to go
 * back to. Images go by their own tags and digests, never by ID, because removing by ID
 * would also take a tag some other repository holds on that image.
 */
function imageCleanupCommand({ remoteDir, imageRepo = '' }, nowMs) {
  if (imageRepo && !IMAGE_REPO_RE.test(imageRepo)) throw new Error(`Refusing image cleanup for odd repository "${imageRepo}".`);
  const cutoff = new Date(nowMs - IMAGE_MAX_AGE_MS).toISOString();
  return [
    '(',
    `repo='${imageRepo}'`,
    `cutoff='${cutoff}'`,
    'containers=$(docker ps -aq) || exit 1',
    `in_use=$(printf '%s\\n' "$containers" | xargs -r docker inspect --format '{{.Image}}') || exit 1`,
    `kept=$(cat ${posix.dirname(remoteDir)}/*/backups/*.files/.env | sed -n 's/^LITEGEN_IMAGE=//p' | tr -d "'" | xargs -r -n 1 docker image inspect --format '{{.Id}}')`,
    `docker image ls --no-trunc --format '{{.ID}}' \${repo:+"$repo"} | sort -u |`,
    `  xargs -r docker image inspect --format '{{.Id}} {{.Created}}' |`,
    `  awk -v cutoff="$cutoff" '$2 < cutoff { print $1 }' |`,
    '  while read -r id; do',
    `    printf '%s\\n' "$in_use" "$kept" | grep -qxF "$id" && continue`,
    `    docker image inspect --format '{{range .RepoTags}}{{println .}}{{end}}{{range .RepoDigests}}{{println .}}{{end}}' "$id" |`,
    `      awk -v repo="$repo" 'repo == "" || index($0, repo ":") == 1 || index($0, repo "@") == 1' |`,
    '      xargs -r docker image rm',
    '  done',
    // Those without a name, which no file can be naming.
    ...(imageRepo ? [] : ['docker image prune -f --filter "until=168h"']),
    ') >/dev/null 2>&1 || true',
  ].join('\n');
}

/**
 * Turn a single-host Caddyfile into a site file the edge Caddy can import.
 *
 * The site blocks are kept as written, so the routing cannot drift from the
 * single-host file. Only what the shared host changes is rewritten: the static
 * roots and the API upstream. The global options block is dropped because an
 * imported file cannot have one (the ACME email lives in the edge Caddyfile), and
 * any global option other than `email` is an error rather than a silent loss.
 */
function renderSiteCaddyfile(source, shared) {
  const out = [`# Generated by deploy.js for shared stack ${shared.stack}. Do not edit on the host.`];
  let depth = 0;
  let inGlobal = false;
  let sites = 0;

  for (const raw of source.split('\n')) {
    const line = raw.trimEnd();
    const trimmed = line.trim();
    if (trimmed.startsWith('#')) continue;
    if (!trimmed) {
      if (depth > 0 && !inGlobal) out.push('');
      continue;
    }

    const opens = (trimmed.match(/\{/g) || []).length;
    const closes = (trimmed.match(/\}/g) || []).length;

    if (depth === 0) {
      if (trimmed === '{') {
        if (sites > 0) throw new Error('Caddyfile: a global options block must come first.');
        inGlobal = true;
        depth = 1;
        continue;
      }
      if (!trimmed.endsWith('{') || trimmed.startsWith('(') || opens !== closes + 1) {
        throw new Error(`Caddyfile: unsupported top-level line for shared mode: "${trimmed}"`);
      }
      sites += 1;
      if (sites > 1) out.push('');
      out.push(line);
      if (shared.dnsTokenEnv) {
        out.push('    tls {', `        dns cloudflare {env.${shared.dnsTokenEnv}}`, '    }');
      }
      depth = 1;
      continue;
    }

    depth += opens - closes;
    if (depth < 0) throw new Error('Caddyfile: unbalanced braces.');

    if (inGlobal) {
      if (depth === 0) { inGlobal = false; continue; }
      if (!/^email\s/.test(trimmed)) {
        throw new Error(`Caddyfile: global option "${trimmed}" cannot move into a shared site file.`);
      }
      continue;
    }

    out.push(
      line
        .replace(/\/srv\/(landing|app)(?![\w-])/g, `${shared.edgeSiteDir}/$1`)
        .replace(/(^|\s)litegen:4000(?=\s|$)/g, `$1${shared.apiAlias}:4000`),
    );
  }

  if (depth !== 0) throw new Error('Caddyfile: unbalanced braces.');
  if (sites === 0) throw new Error('Caddyfile: no site blocks found.');
  const rendered = `${out.join('\n')}\n`;
  const leftover = rendered.match(/\/srv\/\S*|(?:^|\s)litegen:4000\b/m);
  if (leftover) throw new Error(`Caddyfile: "${leftover[0].trim()}" has no shared-host equivalent.`);
  return rendered;
}

/** The site of a server with one stack, served by the `web` service of that stack. */
function ownSite(remoteDir) {
  return {
    remoteDir,
    siteDir: `${remoteDir}/site`,
    compose: 'docker compose --env-file .env -f docker-compose.prod.yml -f docker-compose.web.yml',
  };
}

// What `sitePublishScript` does on each: `load` checks the Caddyfile that has just been
// put in place and makes the running Caddy read it (a reload keeps the old config when
// the new one fails). `before` goes ahead of that, and `undo` belongs to its failure.
function edgeCaddy() {
  const caddy = (verb) => `docker exec ${EDGE_CONTAINER} caddy ${verb} --adapter caddyfile --config ${EDGE_CONFIG}`;
  return { before: [], load: [caddy('validate'), caddy('reload')], undo: [] };
}

function ownCaddy({ remoteDir, compose }) {
  const caddy = (verb) => `caddy ${verb} --adapter caddyfile --config /srv/Caddyfile`;
  const file = '../docker-compose.web.yml';
  return {
    before: [
      `stack() { (cd ${remoteDir} && ${compose} "$@"); }`,
      'up=0',
      `rm -f ${file}.prev`,
      `if [ -f ${file} ]; then cp -p ${file} ${file}.prev; fi`,
    ],
    load: [
      `mv -f ${file}.next ${file}`,
      // In a container of its own, since the first time there is no Caddy to ask.
      `stack run --rm --no-deps -T web ${caddy('validate')}`,
      // Caddy alone: what else is in the stack is for `deploy.js proxy` to start.
      'up=1',
      'stack up -d --no-deps web',
      // `up` leaves a running Caddy on its old config; one it has just started
      // takes a moment before it listens for a reload.
      'tries=0',
      `until stack exec -T web ${caddy('reload')}; do`,
      '  tries=$((tries + 1))',
      '  if [ "$tries" -ge 10 ]; then stack logs --tail 20 web >&2; exit 1; fi',
      '  sleep 1',
      'done',
    ],
    // `up` may have made Caddy's container anew, so the one from before is made again.
    undo: [
      `  if [ ! -f ${file}.prev ]; then`,
      `    if [ "$up" = 1 ]; then ${held('stack rm -sf web')}; fi`,
      `    rm -f ${file}`,
      '    return 0',
      '  fi',
      `  mv -f ${file}.prev ${file}`,
      `  if [ "$up" = 1 ]; then ${held('stack up -d --no-deps web')}; fi`,
    ],
  };
}

/**
 * Publish a site: `shared` mode's, on the edge Caddy, or `ownSite`'s, on the
 * stack's own. Expects <siteDir>/Caddyfile.next to be written, and for the stack's own
 * <remoteDir>/docker-compose.web.yml.next.
 *
 * Every site on a shared host is in one config, so a bad file here would break the
 * next reload for all of them. The candidate is validated in place through the real
 * import, and the EXIT trap puts the previous file back on any failure, including a
 * dropped SSH session. Static files are unpacked to a staging dir first and only
 * swapped in after the reload, so a failure leaves the old site fully intact. The
 * first site is swapped in before it: nobody serves the folder yet, and Caddy would
 * have nothing to serve from it.
 */
function sitePublishScript(site, { dashboardTgz, landingTgz }) {
  const { before, load, undo } = site.compose ? ownCaddy(site) : edgeCaddy();
  return [
    'set -eu',
    `cd ${site.siteDir}`,
    'rm -rf .staging .previous',
    'mkdir -p .staging/app .staging/landing',
    `tar -C .staging/app --strip-components=1 -xzf ${dashboardTgz}`,
    `tar -C .staging/landing --strip-components=1 -xzf ${landingTgz}`,
    'swap_in() {',
    '  mkdir .previous',
    '  for d in app landing; do',
    '    if [ -d "$d" ]; then mv "$d" ".previous/$d"; fi',
    '    mv ".staging/$d" "$d"',
    '  done',
    '  rm -rf .staging .previous',
    '}',
    'rm -f Caddyfile.prev',
    'if [ -f Caddyfile ]; then cp -p Caddyfile Caddyfile.prev; fi',
    ...before,
    'published=0',
    'restore() {',
    '  if [ "$published" = 1 ]; then return 0; fi',
    '  if [ -f Caddyfile.prev ]; then mv -f Caddyfile.prev Caddyfile; else rm -rf Caddyfile app landing; fi',
    ...undo,
    '}',
    // Armed only now: earlier, "no .prev" would wrongly mean "delete the live file".
    'trap restore EXIT',
    ...SIGNALS,
    'if [ ! -f Caddyfile ]; then swap_in; fi',
    'mv -f Caddyfile.next Caddyfile',
    ...load,
    'published=1',
    'if [ -d .staging ]; then swap_in; fi',
  ].join('\n');
}

// A build of the image takes 4.2 GB of memory with one processor, and the usual droplet has 2: so a server that builds its own has
// at least this much swap. One that has less, from an earlier deploy, gets what is missing in a file beside it.
const SWAP_FOR_A_BUILD_GB = 4;

function swapForABuildScript() {
  return [
    "have=$(awk 'NR > 1 { kb += $3 } END { print int(kb / 1048576 + 0.5) }' /proc/swaps)",
    `if [ "$have" -lt ${SWAP_FOR_A_BUILD_GB} ]; then file=/swapfile`,
    'if [ -e "$file" ]; then file=/swapfile-build; fi',
    `fallocate -l $((${SWAP_FOR_A_BUILD_GB} - have))G "$file" && chmod 600 "$file" && mkswap "$file" && swapon "$file" && echo "$file none swap sw 0 0" >> /etc/fstab`,
    'fi',
  ].join('; ');
}

module.exports = {
  resolveSharedConfig,
  composeCommand,
  noPublishedPortsCheck,
  healthCommand,
  imageCleanupCommand,
  renderSiteCaddyfile,
  sitePublishScript,
  ownSite,
  envFileBody,
  stackSettingsCommand,
  dumpName,
  databaseBackupScript,
  backupCommand,
  nightlyBackupScript,
  startScript,
  swapForABuildScript,
};
