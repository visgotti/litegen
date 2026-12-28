#!/usr/bin/env node
'use strict';

/**
 * LiteGen hosted deploy.
 *
 *   node deploy.js provision   Create/reuse the DigitalOcean droplet (proxy + db).
 *   node deploy.js proxy       Build amd64 image -> push GHCR -> droplet pulls + runs.
 *   node deploy.js web         Build dashboard + landing -> ship dist + Caddyfile -> compose up Caddy web tier.
 *   node deploy.js landing     Static-export the Next.js site -> Cloudflare Pages.
 *   node deploy.js all         provision -> proxy -> web -> landing  (full redeploy).
 *
 * Flags:  --dry-run            Print intended actions; make no real API/SSH/registry calls.
 *         --deploy-env <file>  Load this deploy env file instead of .env.deploy.
 *
 * Run `npm ci` in this folder once first. Config comes from .env.deploy
 * (gitignored). See .env.deploy.template.
 * LITEGEN_SHARED_STACK in that file switches on shared-host mode (deploy/shared-host.js).
 */

const { execSync, spawnSync } = require('child_process');
const { createHash, randomBytes } = require('crypto');
const path = require('path');
const fs = require('fs');
const net = require('net');
const sharedHost = require('./deploy/shared-host');

const ROOT = __dirname;

function packages(name) {
  try {
    return require(name);
  } catch (err) {
    if (err.code !== 'MODULE_NOT_FOUND') throw err;
    console.error(`✖ ${name} isn't installed. Run \`npm ci\` in ${__dirname} first.`);
    process.exit(1);
  }
}

// ── Command line ───────────────────────────────────────────────────────────
// Read whole before anything else happens: an argument this script doesn't know
// must not turn a dry run, or a deploy meant for another instance, into a real
// deploy of production.
const TARGETS = {
  provision: 'Create/reuse the DigitalOcean droplet (proxy + db)',
  proxy: 'Build amd64 image → push GHCR → droplet pulls + runs',
  web: 'Build dashboard + landing → ship dist + Caddyfile → compose up Caddy web tier',
  landing: 'Static-export the Next.js site → Cloudflare Pages',
  all: 'provision → proxy → web → landing  (full redeploy)',
};
const TARGET_NAMES = Object.keys(TARGETS);

function usageError(problem) {
  console.error(`✖ ${problem}\n  Usage: node deploy.js <${TARGET_NAMES.join('|')}> [--dry-run] [--deploy-env <file>]`);
  process.exit(2);
}

function parseArgs(argv) {
  const args = { target: '', dryRun: false, envFile: '', help: false };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--dry-run') args.dryRun = true;
    else if (arg === '-h' || arg === '--help') args.help = true;
    else if (arg === '--deploy-env' || arg.startsWith('--deploy-env=')) {
      args.envFile = arg.includes('=') ? arg.slice(arg.indexOf('=') + 1) : argv[++i] || '';
      if (!args.envFile || args.envFile.startsWith('-')) usageError('--deploy-env needs a file');
    } else if (arg.startsWith('-')) usageError(`unknown flag: ${arg}`);
    else if (args.target) usageError(`one target at a time, not ${args.target} and ${arg}`);
    else if (!TARGET_NAMES.includes(arg)) usageError(`unknown target: ${arg}`);
    else args.target = arg;
  }
  return args;
}

const ARGS = parseArgs(process.argv.slice(2));
const DRY_RUN = ARGS.dryRun;
if (!ARGS.target || ARGS.help) {
  console.log(`
  Usage: node deploy.js <target> [--dry-run] [--deploy-env <file>]

  Targets:
${TARGET_NAMES.map((name) => `    ${name.padEnd(11)} ${TARGETS[name]}`).join('\n')}

  Config: .env.deploy (see .env.deploy.template)
`);
  process.exit(0);
}
const { NodeSSH } = packages('node-ssh');

// ── Which instance ─────────────────────────────────────────────────────────
// .env.deploy is litegen.ai's. --deploy-env <file>, or LITEGEN_DEPLOY_ENV, names
// the file of another instance, with a droplet, domain and secrets of its own.
const DEFAULT_ENV_FILE = path.join(ROOT, '.env.deploy');
const NAMED_ENV_FILE = ARGS.envFile || process.env.LITEGEN_DEPLOY_ENV || '';
const ENV_FILE = NAMED_ENV_FILE ? path.resolve(ROOT, NAMED_ENV_FILE) : DEFAULT_ENV_FILE;
const ENV_NAME = path.relative(ROOT, ENV_FILE);

// What makes an instance this one and no other. litegen.ai's own values stand in
// for blanks in .env.deploy alone: any other instance that left one out would
// take over production's droplet, address, site or Pages project.
const LITEGEN_AI = {
  DROPLET_NAME: 'litegen-proxy',
  APP_URL: 'https://app.litegen.ai',
  LITEGEN_CADDYFILE: 'Caddyfile',
  CF_PAGES_PROJECT: 'litegen-landing',
};

// This machine trusts a system/corporate CA that Node's bundled store lacks,
// so global fetch() (the DigitalOcean API) can fail with "fetch failed".
// Re-exec ourselves with --use-system-ca so fetch trusts the OS trust store.
// (The wrangler call below needs the same flag — see deployLanding.)
if (!process.execArgv.includes('--use-system-ca') && !process.env.__LITEGEN_REEXEC) {
  const r = spawnSync(process.execPath, ['--use-system-ca', __filename, ...process.argv.slice(2)], {
    stdio: 'inherit',
    env: { ...process.env, __LITEGEN_REEXEC: '1' },
  });
  process.exit(r.status === null ? 1 : r.status);
}

// A named file that is missing must not fall through to litegen.ai's settings.
if (NAMED_ENV_FILE && !fs.existsSync(ENV_FILE)) {
  console.error(`✖ Deploy env file not found: ${ENV_FILE}`);
  process.exit(1);
}

// ── Load the env file ─────────────────────────────────────────────────────
// `export` before a name is no part of it. A value ends where Compose ends one:
// at its closing quote, or a bare one at a blank followed by a #.
const ENV_LINE = /^\s*(?:export\s+)?([A-Za-z_][\w.-]*)\s*=(.*)$/;
const inFile = new Map();
const lineOf = new Map();
const HAS_ENV_FILE = fs.existsSync(ENV_FILE);
if (HAS_ENV_FILE) {
  for (const [i, line] of fs.readFileSync(ENV_FILE, 'utf8').split('\n').entries()) {
    const t = line.trim();
    if (!t || t.startsWith('#')) continue;
    const [, key, value = ''] = ENV_LINE.exec(t) || [];
    const quoted = /^\s*(["'])(.*?)\1\s*(?:#.*)?$/.exec(value);
    if (!key || (!quoted && /^\s*["']/.test(value))) {
      // Its number alone: what stands there may be a piece of a secret.
      console.error(`✖ Line ${i + 1} of ${ENV_NAME} ${key ? "opens a quote that doesn't end its value: a value is all on one line" : "isn't NAME=value"}.`);
      process.exit(1);
    }
    const says = quoted ? quoted[2] : value.replace(/\s+#.*$/, '').trim();
    // A blank one, as the template has for each of its names, says nothing.
    if (inFile.get(key) && !says) continue;
    if (inFile.get(key) && inFile.get(key) !== says) {
      console.error(`✖ ${key} has two values: on lines ${lineOf.get(key)} and ${i + 1} of ${ENV_NAME}. Take one out.`);
      process.exit(1);
    }
    inFile.set(key, says);
    lineOf.set(key, i + 1);
  }
}
// For what this script uses itself, a value in the real environment wins. The
// file's go no further than this script: `process.env` is what every install and
// build is started with.
const given = Object.fromEntries([...inFile, ...Object.entries(process.env).filter(([, value]) => value)]);

// Shared-host mode: null unless the env file sets LITEGEN_SHARED_STACK. With it
// null, REMOTE_DIR is /opt/litegen and every remote command is the single-host one.
let SHARED;
try {
  SHARED = sharedHost.resolveSharedConfig(given);
} catch (err) {
  console.error(`✖ ${err.message}`);
  process.exit(1);
}
const REMOTE_DIR = SHARED ? SHARED.remoteDir : '/opt/litegen';

// ── Settings ──────────────────────────────────────────────────────────────
// Everything this script itself reads, which never goes to the server. env()
// takes no name that isn't here, so a new one of this script's can't be sent
// along by mistake.
const OWN_SETTINGS = new Set([
  'DO_API_KEY', 'DO_REGION', 'DO_SIZE', 'DO_IMAGE', 'DO_DROPLET_IP',
  'DO_SSH_KEY_PATH', 'DO_SSH_USER', 'DO_SSH_PASSPHRASE', 'DO_SSH_HOST_KEY',
  'GHCR_USER', 'GHCR_TOKEN', 'PROXY_BUILD',
  'CLOUDFLARE_API_TOKEN', 'CLOUDFLARE_ACCOUNT_ID',
  'NEXT_PUBLIC_SITE_URL', 'NEXT_PUBLIC_BASE_PATH', 'LITEGEN_SYNC_KEEP_COMMITTED', 'LITEGEN_DEPLOY_CONVERTER', // for the landing site's build
  'POSTGRES_PASSWORD',
  'LITEGEN_DEPLOY_ENV', 'LITEGEN_SHARED_STACK', 'LITEGEN_SHARED_DNS_TOKEN_ENV', 'LITEGEN_NIGHTLY_BACKUP',
  ...Object.keys(LITEGEN_AI),
]);

// What litegen reads, which does (serverSettings). Its own names begin with
// LITEGEN__, but for a few families; the vendors' are those of the one list there
// is, in the checkout this script deploys. The rest are read by what litegen is
// built with, as by many programs on this machine: the AWS credential chain,
// tracing, the log, the proxy it calls out through and the certificates it trusts.
const VENDOR_SETTINGS = new Set(vendorSettings());
const isAnybodys = (key) => /^(OTEL|AWS)_|^(RUST_LOG|(HTTPS?|ALL|NO)_PROXY|SSL_CERT_(FILE|DIR))$/.test(key);
const isLitegens = (key) => /^LITEGEN__|^LITEGEN_(ASSET|CONFIG|CORS|DATABASE|DB|FAIL_CLOSED|MODELS|REDIS|S3)_/.test(key) || VENDOR_SETTINGS.has(key);
// Where its database is, which the stack says itself.
const isDatabases = (key) => /^LITEGEN_(DB|DATABASE)_|^LITEGEN__DATABASE_URL$/.test(key);

function vendorSettings() {
  const file = 'litegen-core/src/config/mod.rs';
  const [, list = ''] = /const VENDOR_VARIABLES: [^=]+= &\[\n(.*?)\n\];/s.exec(fs.readFileSync(path.join(ROOT, file), 'utf8')) || [];
  // An entry may lie over several lines, and one in a comment is none.
  const names = [...list.replace(/^\s*\/\/.*$/gm, '').matchAll(/\(\s*"([A-Z0-9_]+)",\s*"/g)].map((m) => m[1]);
  if (names.length) return names;
  console.error(`✖ Can't read the names of the vendors' settings in ${file} (VENDOR_VARIABLES).`);
  return process.exit(1);
}

// Its settings that only this shell has, from its last run here perhaps: named
// in a deploy, which sends none of them.
const onlyInShell = Object.keys(process.env).filter((key) => !inFile.has(key) && !OWN_SETTINGS.has(key) && isLitegens(key)).sort();

function env(key) {
  if (!OWN_SETTINGS.has(key)) throw new Error(`${key} is missing from OWN_SETTINGS`);
  return given[key] || '';
}

const listOf = (names) => new Intl.ListFormat('en').format(names);

function required(key) {
  const v = env(key);
  if (!v) { console.error(`✖ Missing required env var: ${key} (set it in ${ENV_NAME})`); process.exit(1); }
  return v;
}

function instance(key) {
  const v = env(key) || (ENV_FILE === DEFAULT_ENV_FILE ? LITEGEN_AI[key] : '');
  if (!v) { console.error(`✖ ${key} is blank in ${ENV_NAME}. Only .env.deploy falls back to litegen.ai's own.`); process.exit(1); }
  return v;
}

// 'ghcr'      → build+push locally, droplet pulls. Needs clean TLS to registries
//               + crates.io (fails behind a TLS-intercepting corporate proxy).
// 'ondroplet' → build natively on the droplet (clean network, native amd64).
const proxyBuild = () => env('PROXY_BUILD') || 'ghcr';

/** Whether the server saves its database every night: unless the env file says off. */
function nightlyBackup() {
  const says = env('LITEGEN_NIGHTLY_BACKUP').toLowerCase() || 'on';
  if (says !== 'on' && says !== 'off') throw new Error(`LITEGEN_NIGHTLY_BACKUP is on or off, not ${says}.`);
  return says === 'on';
}

// The shell's settings would be sent this once: the next deploy finds the file
// that this one saves its droplet and its secrets in, and sends what is there.
function requireEnvFile() {
  if (!HAS_ENV_FILE) throw new Error(`there is no ${ENV_NAME}. Copy .env.deploy.template to it and fill it in: a deploy takes litegen's settings from there.`);
}

/**
 * What litegen itself is started with, by name: what the env file says of it, and that alone. Anything wrong with it throws,
 * so ask for it before anything is made or built.
 */
function serverSettings() {
  requireEnvFile();
  const names = [...inFile.keys()].filter((key) => !OWN_SETTINGS.has(key) && inFile.get(key));
  // A shell that has run litegen here holds settings of its own, down to a sample
  // master key out of a guide. None may take the place of what the file says, be
  // it that a secret, blank there or not there, is to be made.
  const settled = new Set([...[...inFile.keys()].filter((key) => !OWN_SETTINGS.has(key) && !isAnybodys(key)), ...Object.keys(NEW_SECRETS)]);
  const two = [...settled].filter((key) => process.env[key] && process.env[key] !== inFile.get(key));
  if (two.length) throw new Error(`${two.join(' and ')}: this shell has another value than ${ENV_NAME}. Run \`unset ${two.join(' ')}\`, or put the shell's into the file.`);
  if (inFile.get('LITEGEN__COOKIE_INSECURE_DEV') === 'true') {
    throw new Error(`LITEGEN__COOKIE_INSECURE_DEV is for plain HTTP on your own machine: here it would send sign-in cookies unencrypted. Take it out of ${ENV_NAME}.`);
  }
  // A name litegen doesn't read has no business on the server, where its hooks see
  // it and every backup keeps it.
  const strangers = names.filter((key) => !isLitegens(key) && !isAnybodys(key));
  if (strangers.length) {
    const [are, them] = strangers.length > 1 ? ['are no settings', 'them'] : ['is no setting', 'it'];
    const meant = strangers.some((key) => key.startsWith('LITEGEN_')) ? ' Most of its own begin with LITEGEN__, two underscores.' : '';
    throw new Error(`${strangers.join(' and ')} in ${ENV_NAME} ${are} of litegen's, and a deploy would put ${them} on the server. Take ${them} out.${meant}`);
  }
  const elsewhere = names.find(isDatabases);
  if (elsewhere) throw new Error(`${elsewhere} is set, but this stack runs its own Postgres, the one a deploy backs up. Take it out of ${ENV_NAME}.`);
  return {
    // The site puts all of /api on the internet, the metrics too.
    LITEGEN__OBSERVABILITY__METRICS_REQUIRE_AUTH: 'true',
    // Read with jq, or by whatever collects it (docs/monitoring.md).
    LITEGEN__OBSERVABILITY__JSON_LOGS: 'true',
    // It beats litegen's own name for the same setting, so only where that isn't given.
    ...(inFile.get('LITEGEN__OBSERVABILITY__LOG_LEVEL') ? {} : { RUST_LOG: 'info' }),
    ...Object.fromEntries(names.map((key) => [key, inFile.get(key)])),
  };
}

// ── Helpers ───────────────────────────────────────────────────────────────
function resolvePath(p) {
  if (!p) return p;
  if (p.startsWith('~')) return path.join(process.env.HOME, p.slice(1));
  return path.resolve(p);
}

const NODE_BIN_DIR = path.dirname(process.execPath);

// What a command here is started with: this shell's environment, less every
// setting of this script's and of litegen's, and whatever else is named after it:
// docker-compose.yml takes the master key as LITEGEN_MASTER_KEY. An install runs
// the scripts of some 800 packages, and needs none of them. What a command does
// need, it is given by name.
function plainEnv(also = {}) {
  const shell = Object.fromEntries(Object.entries(process.env).filter(([key]) => !OWN_SETTINGS.has(key) && !key.startsWith('LITEGEN_') && !isLitegens(key)));
  return { ...shell, PATH: `${NODE_BIN_DIR}:${process.env.PATH || ''}`, ...also };
}

function run(cmd, opts = {}) {
  console.log(`  $ ${cmd}`);
  if (DRY_RUN) return '';
  return execSync(cmd, { cwd: ROOT, stdio: 'inherit', ...opts, env: plainEnv(opts.env) });
}

// A folder's packages, exactly as its lock file names them.
function installPackages(dir) {
  run('npm ci --no-audit --no-fund', { cwd: path.join(ROOT, dir) });
}

function runCapture(cmd) {
  return execSync(cmd, { cwd: ROOT, encoding: 'utf8', env: plainEnv() }).trim();
}

// Log in to a registry WITHOUT printing the token (run() would echo it to logs).
function dockerLogin(registry, user, token) {
  console.log(`  $ docker login ${registry} -u ${user} --password-stdin  (token hidden)`);
  if (DRY_RUN) return;
  execSync(`docker login ${registry} -u ${user} --password-stdin`, {
    input: token,
    stdio: ['pipe', 'inherit', 'inherit'],
    env: plainEnv(),
  });
}

// Persist (update-or-append) a single KEY=value line in the env file so re-runs
// are stable (droplet IP, host key, generated secrets).
function persistEnvVar(key, value) {
  given[key] = value;
  if (inFile.get(key) === value) { fs.chmodSync(ENV_FILE, 0o600); return; } // as `cp` made it, others may read it
  inFile.set(key, value);
  let lines = fs.existsSync(ENV_FILE) ? fs.readFileSync(ENV_FILE, 'utf8').split('\n') : [];
  let found = false;
  lines = lines.map((line) => {
    if (ENV_LINE.exec(line.trim())?.[1] !== key) return line;
    found = true;
    return `${line.slice(0, line.indexOf('='))}=${value}`;
  });
  if (!found) {
    if (lines.length && lines[lines.length - 1] === '') lines.splice(lines.length - 1, 1);
    lines.push(`${key}=${value}`);
  }
  // Whole or not at all: it holds the only copy of the stack's secrets.
  const next = `${fs.existsSync(ENV_FILE) ? fs.realpathSync(ENV_FILE) : ENV_FILE}.next`;
  fs.rmSync(next, { force: true });
  fs.writeFileSync(next, lines.join('\n').replace(/\n*$/, '\n'), { mode: 0o600 });
  fs.renameSync(next, next.slice(0, -'.next'.length));
}

let _keychainLoaded = false;
function sshConfig(host) {
  const keyPath = resolvePath(env('DO_SSH_KEY_PATH') || path.join(process.env.HOME, '.ssh', 'id_ed25519'));
  const cfg = {
    host,
    username: env('DO_SSH_USER') || 'root',
    keepaliveInterval: 20_000,
    keepaliveCountMax: 30,
  };
  // node-ssh can't parse a passphrase-encrypted key without the passphrase.
  // Prefer the ssh-agent; on macOS, load the key from the keychain into the
  // agent first (idempotent; no-op off macOS or if already loaded).
  if (process.env.SSH_AUTH_SOCK) {
    if (process.platform === 'darwin' && !_keychainLoaded) {
      try { execSync('ssh-add --apple-load-keychain 2>/dev/null'); } catch { /* ignore */ }
      _keychainLoaded = true;
    }
    cfg.agent = process.env.SSH_AUTH_SOCK;
  }
  if (env('DO_SSH_PASSPHRASE')) {
    cfg.privateKeyPath = keyPath;
    cfg.passphrase = env('DO_SSH_PASSPHRASE');
  } else if (!process.env.SSH_AUTH_SOCK) {
    cfg.privateKeyPath = keyPath; // assume unencrypted when no agent/passphrase
  }
  return cfg;
}

// The server is sent every secret there is, so it must be the server and not
// something between here and there. Its host key says which it is, and ssh2 takes
// any key unless it is told what to look for. DO_SSH_HOST_KEY holds the key's
// fingerprint, or several.
async function sshConnect(host) {
  const known = env('DO_SSH_HOST_KEY').split(/[\s,]+/).filter(Boolean);
  const ssh = new NodeSSH();
  let shown = '';
  try {
    await ssh.connect({
      ...sshConfig(host),
      hostVerifier: (key) => { shown = fingerprintOf(key); return known.includes(shown); },
    });
  } catch (err) {
    if (!shown || known.includes(shown)) throw err;
    throw new Error(known.length
      ? `${host} shows another SSH host key than the saved one, so nothing was sent to it.\n` +
        `  Saved: ${known.join(', ')}\n  Shown: ${shown}\n` +
        `  If the server was rebuilt, check the new key on it (ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub)\n` +
        `  and put it in ${ENV_NAME} as DO_SSH_HOST_KEY. If not, something else is answering for it.`
      : `The SSH host key of ${host} isn't saved, so this could be any server: nothing was sent to it.\n` +
        `  Compare the key it shows with the one \`ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub\` prints on the\n` +
        `  server (the droplet's web console), or with what this machine knows: ssh-keygen -l -F ${host}\n` +
        `  If they match, add this line to ${ENV_NAME} and run it again:\n\nDO_SSH_HOST_KEY=${shown}`);
  }
  return ssh;
}

/** A host key's fingerprint, as `ssh-keygen -l` prints it. */
function fingerprintOf(key) {
  return `SHA256:${createHash('sha256').update(key).digest('base64').replace(/=+$/, '')}`;
}

// A droplet made a minute ago is the one server whose key is taken on sight:
// nobody has seen it before. The connection ends before it sends anything.
async function saveHostKey(host) {
  const ssh = new NodeSSH();
  let shown = '';
  try {
    await ssh.connect({ ...sshConfig(host), hostVerifier: (key) => { shown = fingerprintOf(key); return false; } });
  } catch (err) {
    if (!shown) throw err;
  } finally {
    try { ssh.dispose(); } catch { /* ignore */ }
  }
  persistEnvVar('DO_SSH_HOST_KEY', shown);
  console.log(`  Saved its SSH host key in ${ENV_NAME}: ${shown}`);
}

async function sshExec(ssh, cmd, label, stdin) {
  console.log(`  [ssh] ${label || cmd.split('\n')[0]}`);
  if (DRY_RUN) return { code: 0, stdout: '', stderr: '' };
  const result = await ssh.execCommand(cmd, stdin === undefined ? {} : { stdin });
  if (result.stdout) console.log(result.stdout);
  if (result.stderr) console.error(result.stderr);
  if (result.code !== 0) {
    // No exit code: it was killed, or cut off with the connection. What it was to
    // do isn't done.
    const how = result.code !== null ? `failed (exit ${result.code})` : result.signal ? `was killed (${result.signal})` : 'never finished: the connection to the server closed';
    throw new Error(`SSH command ${how}: ${label || cmd}`);
  }
  return result;
}

// Write a file on the server, whole or not at all. The body goes over stdin: in
// a command, any process there could read it from the process list.
async function writeRemote(ssh, remotePath, body, label) {
  await sshExec(ssh, `cat > ${remotePath}.next && mv -f ${remotePath}.next ${remotePath}`, label, body);
}

// The same for secrets: never readable by anyone but root, not for a moment.
async function writeRemoteSecret(ssh, remotePath, body, label) {
  await sshExec(ssh, `umask 077; cat > ${remotePath}.next && mv -f ${remotePath}.next ${remotePath}`, label, body);
}

// Send a file. SFTP says no more of a failure than "Failure", on a full disk too: so
// the file is named, and the server asked for the space left where it goes.
async function sendFile(ssh, local, remotePath) {
  console.log(`  [scp] ${local} -> ${remotePath}`);
  if (DRY_RUN) return;
  try {
    await ssh.putFile(local, remotePath);
  } catch (err) {
    const space = await ssh.execCommand(`df -h ${path.posix.dirname(remotePath)}`).then((r) => r.stdout, () => ''); // '' with the connection gone
    throw new Error(`couldn't send ${local} to ${remotePath}: ${err.message}${space && `\n  The space the server has there:\n${space}`}`);
  }
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// ── Fail-loud guard: no localhost dev URLs leaked into a built bundle ─────
function assertNoLocalhostInBundle(dir, label) {
  console.log(`\n=== Guard: scanning ${label} build output for localhost dev URLs ===`);
  const abs = path.resolve(ROOT, dir);
  if (!fs.existsSync(abs)) {
    throw new Error(`${label}: build output ${dir} does not exist — the build did not produce it. Refusing to deploy.`);
  }
  // Capture each localhost occurrence with leading context. We FAIL on a real
  // wired dev URL, but ALLOW a `??`/`||` fallback default (e.g. the vendored SDK's
  // `baseUrl ?? "http://localhost:4000"`) that the app always overrides — those
  // never become the effective endpoint and would otherwise block every deploy.
  let raw = '';
  try {
    raw = execSync(`grep -rIohE '.{0,24}localhost:[0-9]+' ${JSON.stringify(abs)}`, { encoding: 'utf8', env: plainEnv() });
  } catch (err) {
    if (err.status === 1) raw = '';
    else throw new Error(`${label}: localhost guard grep failed (exit ${err.status}): ${err.message}`);
  }
  const offenders = raw
    .split('\n')
    .map((s) => s.trim())
    .filter(Boolean)
    .filter((occ) => {
      const prefix = occ.slice(0, occ.indexOf('localhost'));
      // Allowed iff it's a fallback default (preceded by `??` or `||`).
      return !/\?\?|\|\|/.test(prefix);
    });
  if (offenders.length) {
    console.error(`\n✖ ${label}: build leaked a localhost dev URL:\n  ${offenders.join('\n  ')}`);
    throw new Error(`${label}: build output references http://localhost:<port> as a wired endpoint. Refusing to deploy a broken bundle.`);
  }
  console.log(`  OK — no wired localhost dev URLs in ${label} output (fallback defaults ignored).`);
}

// ── Fail-loud guard: the landing export we ship is the one this build wrote ─
// Existence is not freshness. Assert the build actually rewrote the directory
// we are about to ship, so a misrouted export can never again publish stale
// HTML over a live site.
function assertFreshExport(dir, startedAt) {
  if (!fs.existsSync(dir)) {
    throw new Error(`landing build produced no ${dir} directory`);
  }
  const indexPath = path.join(dir, 'en.html');
  const stampPath = fs.existsSync(indexPath) ? indexPath : dir;
  const writtenAt = fs.statSync(stampPath).mtimeMs;
  if (writtenAt < startedAt) {
    throw new Error(
      `landing build did not refresh ${stampPath} ` +
        `(last written ${new Date(writtenAt).toISOString()}, build started ` +
        `${new Date(startedAt).toISOString()}). Refusing to ship a stale export.`,
    );
  }
}

// ── DigitalOcean API ──────────────────────────────────────────────────────
const DO_API = 'https://api.digitalocean.com/v2';

async function doApi(method, endpoint, body) {
  const token = required('DO_API_KEY');
  if (DRY_RUN) { console.log(`  [DO ${method}] ${endpoint}${body ? ' ' + JSON.stringify(body) : ''}`); return {}; }
  const res = await fetch(`${DO_API}${endpoint}`, {
    method,
    headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' },
    body: body ? JSON.stringify(body) : undefined,
  });
  const text = await res.text();
  const json = text ? JSON.parse(text) : {};
  if (!res.ok) throw new Error(`DO ${method} ${endpoint} -> ${res.status}: ${json.message || text}`);
  return json;
}

// Upload the local public key to the DO account if absent; return its fingerprint.
async function ensureSshKey() {
  const keyPath = resolvePath(env('DO_SSH_KEY_PATH') || path.join(process.env.HOME, '.ssh', 'id_ed25519'));
  const pubPath = `${keyPath}.pub`;
  if (!fs.existsSync(pubPath)) throw new Error(`Public key not found: ${pubPath}`);
  const pub = fs.readFileSync(pubPath, 'utf8').trim();
  const pubCore = pub.split(/\s+/).slice(0, 2).join(' '); // type + base64 (ignore comment)

  if (DRY_RUN) { console.log(`  [DO] ensure SSH key from ${pubPath}`); return 'dry-run-fingerprint'; }

  const { ssh_keys = [] } = await doApi('GET', '/account/keys?per_page=200');
  const existing = ssh_keys.find((k) => (k.public_key || '').split(/\s+/).slice(0, 2).join(' ') === pubCore);
  if (existing) { console.log(`  SSH key already in DO account (fingerprint ${existing.fingerprint}).`); return existing.fingerprint; }

  const created = await doApi('POST', '/account/keys', { name: `litegen-deploy-${Date.now()}`, public_key: pub });
  console.log(`  Uploaded SSH key to DO account (fingerprint ${created.ssh_key.fingerprint}).`);
  return created.ssh_key.fingerprint;
}

function publicIpv4(droplet) {
  const v4 = (droplet.networks && droplet.networks.v4) || [];
  const pub = v4.find((n) => n.type === 'public');
  return pub ? pub.ip_address : '';
}

async function waitForSsh(host, tries = 40) {
  process.stdout.write('  Waiting for SSH (port 22)');
  for (let i = 0; i < tries; i++) {
    const ok = await new Promise((resolve) => {
      const sock = net.connect({ host, port: 22, timeout: 4000 });
      sock.on('connect', () => { sock.destroy(); resolve(true); });
      sock.on('error', () => resolve(false));
      sock.on('timeout', () => { sock.destroy(); resolve(false); });
    });
    if (ok) { process.stdout.write(' up!\n'); return; }
    process.stdout.write('.');
    await sleep(5000);
  }
  process.stdout.write('\n');
  throw new Error(`SSH never came up on ${host}:22`);
}

// ── Target: provision ──────────────────────────────────────────────────────
const DROPLET_TAG = 'litegen';

async function provision() {
  // The shared host is built separately and is not tagged as a LiteGen droplet, so
  // the lookup below would miss it and create (and bill) a new one.
  if (SHARED) {
    throw new Error(`shared stack ${SHARED.stack} runs on an existing host; set DO_DROPLET_IP instead of provisioning`);
  }
  requireEnvFile();
  required('DO_API_KEY');
  const dropletName = instance('DROPLET_NAME');
  console.log('\n=== Provisioning DigitalOcean droplet ===');

  // Idempotent: reuse an existing tagged droplet instead of creating a second.
  if (!DRY_RUN) {
    const { droplets = [] } = await doApi('GET', `/droplets?tag_name=${DROPLET_TAG}&per_page=200`);
    const existing = droplets.find((d) => d.name === dropletName);
    if (existing) {
      const ip = publicIpv4(existing);
      console.log(`  Reusing existing droplet ${existing.id} (${ip || 'no public IP yet'}).`);
      if (ip) { persistEnvVar('DO_DROPLET_IP', ip); await waitForSsh(ip); }
      return ip;
    }
  } else {
    console.log(`  [dry-run] would look for the droplet ${dropletName} first, and use it again if it is there. Otherwise:`);
  }

  const fingerprint = await ensureSshKey();
  const region = env('DO_REGION') || 'nyc3';
  const size = env('DO_SIZE') || 's-1vcpu-2gb';
  const image = env('DO_IMAGE') || 'ubuntu-24-04-x64';
  console.log(`  Creating ${size} / ${region} / ${image} ...`);

  const { droplet } = await doApi('POST', '/droplets', {
    name: dropletName,
    region, size, image,
    ssh_keys: [fingerprint],
    tags: [DROPLET_TAG],
    monitoring: true,
    ipv6: false,
  });
  if (DRY_RUN) { console.log('  [dry-run] would poll for active droplet + IP.'); return ''; }

  // Poll until active with a public IP.
  let ip = '';
  for (let i = 0; i < 60; i++) {
    const { droplet: d } = await doApi('GET', `/droplets/${droplet.id}`);
    ip = publicIpv4(d);
    if (d.status === 'active' && ip) break;
    process.stdout.write(i === 0 ? '  Waiting for droplet to become active.' : '.');
    await sleep(5000);
  }
  process.stdout.write('\n');
  if (!ip) throw new Error('Droplet never reported a public IPv4 address.');
  console.log(`  Droplet active at ${ip}.`);
  persistEnvVar('DO_DROPLET_IP', ip);
  await waitForSsh(ip);
  await saveHostKey(ip);
  return ip;
}

// ── Target: proxy (build image, push GHCR, deploy compose on droplet) ──────
function ghcrImageRef() {
  const repoOwner = (env('GHCR_USER') || runCapture('git remote get-url origin').match(/github\.com[:/]([^/]+)/)[1]).toLowerCase();
  return `ghcr.io/${repoOwner}/litegen`;
}

// What the Dockerfile copies into the server's image: its whole build context.
const IMAGE_FILES = [
  'Dockerfile', '.cargo/config.toml', 'litegen-core/Cargo.toml', 'litegen-core/Cargo.lock', 'litegen-core/build.rs', 'litegen-core/src', 'litegen-core/migrations', 'models',
  'packages/3d-converter/Cargo.toml', 'packages/3d-converter/mesh',
];

// The commit, and a hash of the files when they differ from it: a build is
// skipped when the server has an image of that tag, so no tag may ever name two
// different images.
function imageTag() {
  const sha = runCapture('git rev-parse HEAD');
  if (!runCapture(`git status --porcelain -- ${IMAGE_FILES.join(' ')}`)) return sha;
  const hash = createHash('sha256');
  const add = (file) => {
    const at = fs.statSync(path.join(ROOT, file), { throwIfNoEntry: false });
    if (at && at.isDirectory()) fs.readdirSync(path.join(ROOT, file)).sort().forEach((name) => add(`${file}/${name}`));
    else if (at) hash.update(`${file}\0${at.size}\0`).update(fs.readFileSync(path.join(ROOT, file)));
  };
  IMAGE_FILES.forEach(add);
  return `${sha}-${hash.digest('hex').slice(0, 12)}`;
}

const COMPOSE_PROJECT = SHARED ? SHARED.stack : 'litegen';
const COMPOSE = SHARED ? sharedHost.composeCommand(SHARED) : 'docker compose --env-file .env -f docker-compose.prod.yml';
const STACK = { remoteDir: REMOTE_DIR, project: COMPOSE_PROJECT, compose: COMPOSE };

// Hex, so that nothing anywhere has to escape them.
const NEW_SECRETS = {
  LITEGEN__MASTER_KEY: () => randomBytes(32).toString('hex'),
  POSTGRES_PASSWORD: () => randomBytes(24).toString('hex'),
  LITEGEN__SECRETS_KEY: () => randomBytes(32).toString('base64'), // the form litegen takes it in
  LITEGEN__OBSERVABILITY__METRICS_TOKEN: () => randomBytes(32).toString('hex'),
};

// Those that litegen runs without: it can't store provider keys then, or its metrics
// open to the master key alone. A server that has one is not to lose it.
const DOES_WITHOUT = ['LITEGEN__SECRETS_KEY', 'LITEGEN__OBSERVABILITY__METRICS_TOKEN'];

// Those that a deploy can't change on a server that has a database: the service that
// is given each, and what no other value does.
const KEPT_SECRETS = {
  POSTGRES_PASSWORD: ['db', 'opens its database'],
  LITEGEN__SECRETS_KEY: ['litegen', 'reads the provider keys in its database'],
};

// Blank secrets are made for a new stack. A server that has a database already was
// given others: made-up or changed ones would lock litegen out of it.
async function settleSecrets(ssh, host) {
  const blank = Object.keys(NEW_SECRETS).filter((key) => !given[key]);
  if (DRY_RUN) {
    if (blank.length) console.log(`  [dry-run] would make ${blank.join(', ')} for a server with no database yet.`);
    return;
  }
  const volumes = await ssh.execCommand('if command -v docker >/dev/null 2>&1; then docker volume ls -q; fi');
  if (volumes.code !== 0) throw new Error(`couldn't list the volumes on ${host}: ${volumes.stderr}`);
  if (volumes.stdout.split('\n').includes(`${COMPOSE_PROJECT}_litegen_db`)) {
    const there = await settingsOf(ssh, host);
    const needed = blank.filter((key) => !DOES_WITHOUT.includes(key) || there[key]);
    if (needed.length) throw new Error(`${needed.join(' and ')} blank in ${ENV_NAME}, but ${host} already has a database, made with others. Put those back: they are in ${REMOTE_DIR} there, in .env or litegen.env.`);
    for (const [key, [service, does]] of Object.entries(KEPT_SECRETS)) {
      if (!there[key] || there[key] === given[key]) continue;
      throw new Error(`${key} in ${ENV_NAME} isn't the one ${host} runs with, and no other ${does}.\n` +
        `  If it has a $ or a quote in it: older deploys sent it unquoted, and Docker Compose changed it on the way.\n` +
        `  Put in ${ENV_NAME}, in single quotes, what this prints on the server:\n\n` +
        `cd ${REMOTE_DIR} && ${COMPOSE} exec ${service} printenv ${key}\n\n` +
        `  To give the server another one, change it there first.`);
    }
    sayWhatGoes(there, host);
    return;
  }
  if (!blank.length) return;
  for (const key of blank) persistEnvVar(key, NEW_SECRETS[key]());
  console.log(`  Made ${blank.join(', ')} for this stack and saved them in ${ENV_NAME}. Keep a copy of that file: the server's data can't be read without them.`);
}

// What the stack of 23 December 2026 set by itself, to what LiteGen does anyway. No env file ever had it.
const SET_BY_ITSELF = { LITEGEN__MODE: 'single_tenant', LITEGEN__AUTH__ALLOW_PASSWORD: 'true', LITEGEN__IMAGE_STORAGE__BACKEND: 'local' };

// An older copy of the env file than the one the server was last deployed from
// lacks what was added since. Going without it can be meant, so it is only said.
function sayWhatGoes(there, host) {
  const settings = serverSettings();
  const compose = fs.readFileSync(path.join(ROOT, 'deploy/docker-compose.prod.yml'), 'utf8');
  const gone = Object.keys(there).filter((key) => there[key] && there[key] !== SET_BY_ITSELF[key] && !settings[key] && !isDatabases(key) && !compose.includes(` ${key}:`)).sort();
  if (gone.length) console.log(`\n  ${host} runs with ${listOf(gone)}, which ${ENV_NAME} doesn't have. After this deploy it won't.`);
}

/** What a server's stack runs with, as Compose reads its files. Its values are never printed. */
async function settingsOf(ssh, host) {
  const { code, stdout, stderr } = await ssh.execCommand(sharedHost.stackSettingsCommand(STACK));
  if (code !== 0) throw new Error(`couldn't read what ${host} runs with: ${stderr}`);
  if (!stdout) return {};
  const { db, litegen } = JSON.parse(stdout.replaceAll('$$', '$')).services; // Compose prints a $ as $$
  return { ...db.environment, ...litegen.environment };
}

async function deployProxy() {
  serverSettings();
  const nightly = nightlyBackup();
  if (onlyInShell.length) {
    console.log(`\n  This shell also has ${listOf(onlyInShell)}. Not in ${ENV_NAME}, ${onlyInShell.length > 1 ? 'they do' : 'it does'}n't go to the server.`);
  }
  const host = required('DO_DROPLET_IP');
  const appUrl = instance('APP_URL');

  const image = ghcrImageRef();
  const tag = imageTag();
  const imageSha = `${image}:${tag}`;
  const imageLatest = `${image}:latest`;
  const ghUser = env('GHCR_USER') || runCapture('git remote get-url origin').match(/github\.com[:/]([^/]+)/)[1];
  const mode = proxyBuild();

  // The server is reached, and what it will be given put together, before
  // anything is built: what is wrong with either shows in seconds.
  const first = DRY_RUN ? null : await sshConnect(host);
  try { await settleSecrets(first, host); } finally { if (first) first.dispose(); }
  const settings = serverSettings();
  const litegenEnv = sharedHost.envFileBody(settings);
  const composeEnv = sharedHost.envFileBody({
    LITEGEN_IMAGE: imageSha,
    POSTGRES_PASSWORD: env('POSTGRES_PASSWORD'),
    ...(SHARED ? { LITEGEN_EDGE_ALIAS: SHARED.apiAlias } : {}),
  });

  if (mode === 'ghcr') {
    const ghToken = required('GHCR_TOKEN');
    console.log(`\n=== Building + pushing proxy image ${imageSha} (mode: ghcr) ===`);
    // Cross-build for the amd64 droplet (Mac is arm64). docker-container driver
    // is required for --push. `server` is the image without the dashboard,
    // which Caddy serves here (Dockerfile).
    run(`docker buildx inspect litegen-builder >/dev/null 2>&1 || docker buildx create --name litegen-builder --driver docker-container --bootstrap`);
    dockerLogin('ghcr.io', ghUser, ghToken);
    run(`docker buildx build --builder litegen-builder --platform linux/amd64 --push --target server --build-arg LITEGEN_COMMIT=${tag} -t ${imageSha} -t ${imageLatest} .`);
  }

  console.log(`\n=== Deploying proxy + db to ${host} (build mode: ${mode}) ===`);
  let ssh = DRY_RUN ? null : await sshConnect(host);
  try {
    await sshExec(ssh,
      `command -v docker >/dev/null 2>&1 || (curl -fsSL https://get.docker.com | sh)
       systemctl enable --now docker 2>/dev/null || true
       docker compose version >/dev/null 2>&1 || (apt-get update -qq && apt-get install -y -qq docker-compose-plugin)`,
      'ensure docker + compose');

    if (mode === 'ondroplet') {
      await buildOnDroplet(ssh, host, imageSha, imageLatest);
      // The detached build outlives the SSH channel; reconnect fresh for compose.
      if (!DRY_RUN) { try { ssh.dispose(); } catch { /* ignore */ } ssh = await sshConnect(host); }
    } else {
      // Droplet must authenticate to pull the (private) GHCR image.
      await sshExec(ssh, `docker login ghcr.io -u ${ghUser} --password-stdin`, 'ghcr login (droplet)', required('GHCR_TOKEN'));
    }

    // The new version's files wait in a folder of their own until the database is
    // backed up: a deploy that stops before that leaves the ones the server runs with.
    const next = `${REMOTE_DIR}/next`;
    await sshExec(ssh, `mkdir -p ${REMOTE_DIR} && rm -rf ${next} && mkdir -m 700 ${next}`, `mkdir ${next}`);
    const composeFiles = ['docker-compose.prod.yml', ...(SHARED ? ['docker-compose.shared.yml'] : [])];
    for (const name of composeFiles) await writeRemote(ssh, `${next}/${name}`, fs.readFileSync(path.join(ROOT, 'deploy', name), 'utf8'), `write ${name}`);
    // .env is what Compose fills the compose file in with; litegen.env is what
    // litegen itself is started with.
    await writeRemoteSecret(ssh, `${next}/.env`, composeEnv, 'write droplet .env');
    await writeRemoteSecret(ssh, `${next}/litegen.env`, litegenEnv, `write litegen's settings: ${Object.keys(settings).join(', ')}`);

    if (SHARED) await sshExec(ssh, sharedHost.noPublishedPortsCheck(SHARED), 'refuse any published host port');
    // ondroplet: image is already local — skip the registry pull.
    if (mode === 'ghcr') await sshExec(ssh, `cd ${next} && ${COMPOSE} pull`, 'compose pull');

    // The script stays on the server, for cron.
    const dump = sharedHost.dumpName(Date.now());
    await writeRemote(ssh, `${REMOTE_DIR}/backup.sh`, sharedHost.databaseBackupScript(STACK), 'write backup.sh');
    try {
      await sshExec(ssh, sharedHost.backupCommand(STACK, dump), 'back up the database');
    } catch (err) {
      throw new Error(`couldn't back up the database, so the new version was not started: ${err.message}`);
    }
    await sshExec(ssh, sharedHost.startScript(STACK, [...composeFiles, '.env', 'litegen.env'], dump), 'put the new files in place and start the new version');

    // Health check.
    console.log('\n  Waiting for proxy health (/health/live)...');
    let healthy = false;
    if (!DRY_RUN) {
      for (let i = 0; i < 40; i++) {
        const res = await ssh.execCommand(SHARED ? sharedHost.healthCommand(SHARED) : 'curl -sf http://127.0.0.1:4000/health/live');
        if (res.code === 0) { healthy = true; break; }
        await sleep(3000);
      }
      if (!healthy) {
        console.error('  ✗ Health check did not pass within 120s — dumping logs:');
        await sshExec(ssh, `cd ${REMOTE_DIR} && ${COMPOSE} logs --tail 80`, 'compose logs');
        // Abort with a non-zero exit instead of falsely reporting success. In
        // `deployAll` this also stops the subsequent web/landing steps from
        // shipping a fresh dashboard bundle pointed at a backend that is down.
        throw new Error('proxy failed its /health/live check — aborting deploy (docs/RUNBOOK.md, "Rolling a deploy back")');
      }
      console.log('  Proxy is healthy.');
    }
    await sayWhatRuns(ssh, tag);

    try {
      await sshExec(ssh, sharedHost.nightlyBackupScript(STACK, nightly), nightly ? 'have the database backed up every night' : 'no backup every night');
    } catch (err) {
      // The new version runs, and was backed up. The next deploy tries again.
      console.error(`  ⚠ The nightly backup isn't set up: ${err.message}`);
    }

    try {
      await sshExec(ssh, sharedHost.imageCleanupCommand({ remoteDir: REMOTE_DIR, imageRepo: SHARED ? image : '' }, Date.now()), 'remove old images');
    } catch (err) {
      // The new version runs. The next deploy removes them.
      console.error(`  ⚠ Old images may be left on the server: ${err.message}`);
    }
    console.log(SHARED
      ? `\n  Proxy live on the edge network as ${SHARED.apiAlias}:4000`
      : `\n  Proxy live. The public reaches it at ${appUrl}/api, which \`node deploy.js web\` serves.`);
  } finally {
    if (ssh) ssh.dispose();
  }
}

// The server's own word for what it runs now. One that a container of the last deploy
// gives is another than what was sent, and a version from before it could say so gives none.
async function sayWhatRuns(ssh, sent) {
  const cmd = `cd ${REMOTE_DIR} && ${COMPOSE} exec -T litegen /app/litegen --version`;
  if (DRY_RUN) { console.log(`  [dry-run] ssh$ ${cmd}`); return; }
  const says = await ssh.execCommand(cmd);
  const [version, commit] = /^litegen \S+ \(([0-9a-f]+(?:-[0-9a-f]+)?)\)$/m.exec(says.stdout) || [];
  if (!version) return;
  console.log(`  It runs ${version}.`);
  // As litegen-core/build.rs shortens it.
  const short = sent.replace(/^([0-9a-f]{7})[0-9a-f]{33}/, '$1');
  if (commit !== short) console.error(`  ⚠ That is commit ${commit}, not ${short}, which this deploy sent: is an old container still there?`);
}

// Read a remote file via a FRESH short-lived SSH connection (resilient to the
// long-build connection dropping). Returns the contents, or null if the file
// is absent or the connection fails transiently.
async function readRemoteFile(host, remotePath) {
  let ssh;
  try {
    ssh = await sshConnect(host);
    const res = await ssh.execCommand(`cat ${remotePath} 2>/dev/null`);
    return res.code === 0 ? res.stdout : null;
  } catch {
    return null; // transient failure — caller keeps polling
  } finally {
    if (ssh) { try { ssh.dispose(); } catch { /* ignore */ } }
  }
}

// Build the image natively on the droplet (clean network, native amd64). Used
// when local egress to registries/crates.io is intercepted by a corporate TLS
// proxy, or to skip slow QEMU cross-builds.
//
// The compile can run 10-20 min on a small box — far longer than a flaky
// SSH channel reliably survives. So we (a) skip entirely if the image already
// exists, and (b) run the build DETACHED (setsid + status file) and poll with
// fresh connections, so a dropped channel can't kill or stall the build.
async function buildOnDroplet(ssh, host, imageSha, imageLatest) {
  // Idempotent: a prior (even crashed) run may have finished the image.
  if (!DRY_RUN) {
    const have = await ssh.execCommand(`docker image inspect ${imageSha} >/dev/null 2>&1 && echo yes || echo no`);
    if (have.stdout.trim() === 'yes') { console.log('  Image already built on droplet — skipping build.'); return; }
    // If a build is already in progress (e.g. an orphan from a dropped run),
    // adopt it: poll for the image instead of starting a competing build.
    // The `[d]ocker` char-class keeps this pattern from matching the shell that
    // runs the pgrep itself (whose argv literally contains the pattern string),
    // which would otherwise always report a phantom "build already running". The
    // space ends the tag: a changed tree's starts with its commit's.
    const running = await ssh.execCommand(`pgrep -f "[d]ocker build .*-t ${imageSha} " >/dev/null 2>&1 && echo yes || echo no`);
    if (running.stdout.trim() === 'yes') {
      console.log('  A build for this image is already running on the droplet — waiting for it.');
      return await waitForImage(host, ssh, imageSha);
    }
  }

  console.log('  Building image on the droplet (native amd64)...');
  await sshExec(ssh, sharedHost.swapForABuildScript(), 'have the swap that a build needs');

  // Never litegen-core/target/.
  const ctx = '/tmp/litegen-ctx.tgz';
  run(`COPYFILE_DISABLE=1 tar czf ${ctx} -C ${JSON.stringify(ROOT)} ${IMAGE_FILES.join(' ')}`);
  await sshExec(ssh, `rm -rf ${REMOTE_DIR}/build && mkdir -p ${REMOTE_DIR}/build`, 'reset build dir');
  await sendFile(ssh, ctx, `${REMOTE_DIR}/ctx.tgz`);
  if (!DRY_RUN) fs.unlinkSync(ctx);
  await sshExec(ssh, `tar xzf ${REMOTE_DIR}/ctx.tgz -C ${REMOTE_DIR}/build`, 'extract build context');

  // Detached build (survives SSH drops); status + log land in the build dir.
  await sshExec(ssh,
    `cd ${REMOTE_DIR}/build && rm -f build.status build.log && \
     setsid sh -c 'docker build --target server --build-arg LITEGEN_COMMIT=${imageSha.slice(imageSha.lastIndexOf(':') + 1)} -t ${imageSha} -t ${imageLatest} . > build.log 2>&1; echo $? > build.status' < /dev/null > /dev/null 2>&1 &`,
    'start detached build');
  if (DRY_RUN) return;
  await waitForImage(host, ssh, imageSha);
}

// True if the image exists on the droplet (checked over a fresh connection).
async function remoteImageExists(host, imageSha) {
  let ssh;
  try {
    ssh = await sshConnect(host);
    const r = await ssh.execCommand(`docker image inspect ${imageSha} >/dev/null 2>&1 && echo yes || echo no`);
    return r.stdout.trim() === 'yes';
  } catch {
    return false;
  } finally {
    if (ssh) { try { ssh.dispose(); } catch { /* ignore */ } }
  }
}

// Poll (with fresh connections) until the detached build's status file reports
// success, or the image otherwise appears (covers an adopted orphan build that
// has no status file). Throws with the build-log tail on failure/timeout.
async function waitForImage(host, ssh, imageSha) {
  console.log('  Building on droplet (polling every 15s, up to ~45m)...');
  for (let i = 0; i < 180; i++) {
    await sleep(15000);
    const status = await readRemoteFile(host, `${REMOTE_DIR}/build/build.status`);
    if (status !== null && status.trim() !== '') {
      if (status.trim() === '0') { console.log('  On-droplet build complete.'); return; }
      const log = (await readRemoteFile(host, `${REMOTE_DIR}/build/build.log`)) || '';
      throw new Error(`On-droplet build failed (exit ${status.trim()}). Last lines:\n` + log.split('\n').slice(-40).join('\n'));
    }
    if (await remoteImageExists(host, imageSha)) { console.log('  Image is present on droplet.'); return; }
    if (i % 4 === 0) process.stdout.write(`  ...still building (${(i + 1) * 15}s elapsed)\n`);
  }
  throw new Error('On-droplet build timed out after ~45 minutes.');
}

/** Whether `web` puts the 3D converter's page (apps/3d-converter) into the site, at /3d-converter/. */
function deploysConverter() {
  const says = env('LITEGEN_DEPLOY_CONVERTER').toLowerCase() || 'false';
  if (says !== 'true' && says !== 'false') throw new Error(`LITEGEN_DEPLOY_CONVERTER is true or false, not ${says}.`);
  return says === 'true';
}

// The converter's page, on the converter as it is in this checkout.
function buildConverter() {
  console.log('\n=== Building the 3D converter (packages/3d-converter/js → apps/3d-converter/dist) ===');
  installPackages('packages/3d-converter/js');
  run('npm run build', { cwd: path.join(ROOT, 'packages', '3d-converter', 'js') });
  installPackages('packages/3d-viewer');
  installPackages('apps/3d-converter');
  run('npm run build', { cwd: path.join(ROOT, 'apps', '3d-converter') });
}

/** The converter's page as part of the landing export `out`, or the one an earlier deploy left there taken out. */
function placeConverter(out, wanted) {
  if (DRY_RUN) return;
  fs.rmSync(path.join(out, '3d-converter'), { recursive: true, force: true });
  if (wanted) fs.cpSync(path.join(ROOT, 'apps', '3d-converter', 'dist'), path.join(out, '3d-converter'), { recursive: true });
}

// What the landing site's build is given, wherever the site goes. `converter`:
// whether its page goes with it, for the site to link.
//
// NEXT_DIST_DIR must be `out`, the folder that is shipped: with `output: 'export'`
// in next.config.ts, `distDir` IS where the export goes. This used to be
// `.next-prod`: the export landed there, `out/` kept what an earlier build had
// left, and a month-old site went over the live one (2026-08-16). It doesn't keep
// this build off a running `next dev`: Next compiles every production export in
// `.next`, so stop `next dev` before deploying from the same checkout.
const landingBuild = ({ converter = false } = {}) => ({
  NODE_ENV: 'production',
  NEXT_DIST_DIR: 'out',
  NEXT_PUBLIC_SITE_URL: env('NEXT_PUBLIC_SITE_URL'),
  NEXT_PUBLIC_BASE_PATH: env('NEXT_PUBLIC_BASE_PATH'),
  LITEGEN_SYNC_KEEP_COMMITTED: env('LITEGEN_SYNC_KEEP_COMMITTED'),
  ...(converter ? { NEXT_PUBLIC_CONVERTER: 'true' } : {}),
});

// ── Target: web (build dashboard + landing -> ship dist + Caddyfile -> compose up web tier) ─
//
// Caddy (the `web` service) terminates TLS via automatic Let's Encrypt and serves
//   litegen.ai      → the static Next.js landing export   (/srv/landing), with the
//                     3D converter's page in it when LITEGEN_DEPLOY_CONVERTER is true
//   app.litegen.ai  → the dashboard SPA (/srv/app) + the API reverse-proxied under /api
async function deployWeb() {
  const host = required('DO_DROPLET_IP');
  const appUrl = instance('APP_URL');
  const apiBase = `${appUrl}/api`;
  const caddyfile = instance('LITEGEN_CADDYFILE');

  const dashboardDir = path.join(ROOT, 'dashboard');
  const dashboardTgz = '/tmp/litegen-dashboard-dist.tgz';
  const remoteDashboardTgz = `${REMOTE_DIR}/litegen-dashboard-dist.tgz`;

  const landingDir = path.join(ROOT, 'apps', 'landing');
  const landingOut = path.join(landingDir, 'out');
  const landingTgz = '/tmp/litegen-landing-dist.tgz';
  const remoteLandingTgz = `${REMOTE_DIR}/litegen-landing-dist.tgz`;

  // Rendered before the builds: a Caddyfile shared mode cannot carry fails in
  // seconds instead of after a full dashboard + landing build.
  const site = SHARED || sharedHost.ownSite(REMOTE_DIR);
  const caddyfileSource = fs.readFileSync(path.join(ROOT, 'deploy', caddyfile), 'utf8');
  const siteCaddyfile = SHARED ? sharedHost.renderSiteCaddyfile(caddyfileSource, SHARED) : caddyfileSource;
  const converter = deploysConverter();

  // Its WebAssembly needs tools few computers have: without them it fails here, in seconds.
  if (converter) buildConverter();

  // ── Build dashboard (Vite SPA → dashboard/dist) ──
  console.log(`\n=== Building dashboard (VITE_API_URL=${apiBase}) ===`);
  if (!DRY_RUN) {
    // It is built on the SDK's dist/, which git doesn't hold: what lies there
    // may be older than this checkout, or not there at all.
    installPackages('sdks/typescript');
    run('npm run build', { cwd: path.join(ROOT, 'sdks', 'typescript') });
    installPackages('packages/3d-viewer');
    installPackages('dashboard');
    run(`npm run build`, {
      cwd: dashboardDir,
      env: { VITE_API_URL: apiBase },
    });
    assertNoLocalhostInBundle('dashboard/dist', 'dashboard');
  } else {
    console.log('  [dry-run] skipping dashboard build.');
  }

  // ── Build landing (Next.js static export → apps/landing/out) ──
  // A failed build aborts the deploy.
  console.log('\n=== Building landing (Next.js static export → apps/landing/out) ===');
  if (!DRY_RUN) {
    installPackages('apps/landing');
    const buildStartedAt = Date.now();
    try {
      run(`npm run build`, {
        cwd: landingDir,
        env: landingBuild({ converter }),
      });
      assertFreshExport(landingOut, buildStartedAt);
      placeConverter(landingOut, converter);
      // NOTE: no localhost guard here — the landing is a marketing/docs site that
      // intentionally shows `http://localhost:4000` in API code-examples. The guard
      // is for the dashboard, whose wired API base must never be localhost.
      console.log('  Landing build OK.');
    } catch (err) {
      // Do NOT substitute a placeholder and continue: it would replace the live
      // site. Abort instead — the running site stays untouched and the operator
      // gets a non-zero exit to fix the build and re-run.
      console.error(`\n  ✗ Landing build FAILED: ${err.message}`);
      throw new Error('landing build failed — aborting deploy so the live site is not overwritten');
    }
  } else {
    console.log('  [dry-run] skipping landing build.');
  }

  // ── Package both dists separately ──
  console.log('\n=== Packaging dashboard dist ===');
  if (!DRY_RUN) {
    run(`COPYFILE_DISABLE=1 tar -C ${JSON.stringify(dashboardDir)} -czf ${dashboardTgz} dist`);
  }

  console.log('\n=== Packaging landing dist ===');
  if (!DRY_RUN) {
    // Tar the chosen source dir's contents under a single top-level component so
    // the remote `--strip-components=1` extraction lands the files at the root.
    run(`COPYFILE_DISABLE=1 tar -C ${JSON.stringify(landingDir)} -czf ${landingTgz} ${JSON.stringify(path.basename(landingOut))}`);
  }

  console.log(`\n=== Shipping the dashboard, the landing and deploy/${caddyfile} to ${host} ===`);
  let ssh = DRY_RUN ? null : await sshConnect(host);
  try {
    await sshExec(ssh, `mkdir -p ${REMOTE_DIR} ${site.siteDir}`, `mkdir ${REMOTE_DIR} ${site.siteDir}`);
    await sendFile(ssh, dashboardTgz, remoteDashboardTgz);
    await sendFile(ssh, landingTgz, remoteLandingTgz);
    if (!SHARED) {
      await writeRemote(ssh, `${REMOTE_DIR}/docker-compose.web.yml.next`, fs.readFileSync(path.join(ROOT, 'deploy', 'docker-compose.web.yml'), 'utf8'), 'write candidate web compose');
    }
    await writeRemote(ssh, `${site.siteDir}/Caddyfile.next`, siteCaddyfile, 'write candidate site Caddyfile');
    await sshExec(ssh,
      sharedHost.sitePublishScript(site, { dashboardTgz: remoteDashboardTgz, landingTgz: remoteLandingTgz }),
      'validate the Caddyfile, reload Caddy with it, then swap in static files');
    if (!SHARED) await sshExec(ssh, `cd ${REMOTE_DIR} && ${site.compose} ps`, 'compose ps');

    console.log(`\n  Site published to ${site.siteDir}. Dashboard: ${appUrl}/  API: ${apiBase}`);
  } finally {
    if (ssh) { try { ssh.dispose(); } catch { /* ignore */ } }
    if (!DRY_RUN) {
      try { fs.unlinkSync(dashboardTgz); } catch { /* ignore */ }
      try { fs.unlinkSync(landingTgz); } catch { /* ignore */ }
    }
  }
}

// ── Target: landing (static export -> Cloudflare Pages) ────────────────────
function deployLanding() {
  required('CLOUDFLARE_API_TOKEN');
  required('CLOUDFLARE_ACCOUNT_ID');
  const project = instance('CF_PAGES_PROJECT');
  const outDir = 'apps/landing/out';
  const cfEnv = {
    CLOUDFLARE_API_TOKEN: env('CLOUDFLARE_API_TOKEN'),
    CLOUDFLARE_ACCOUNT_ID: env('CLOUDFLARE_ACCOUNT_ID'),
    // wrangler talks to the CF API over Node fetch — trust the OS CA store.
    NODE_OPTIONS: `${process.env.NODE_OPTIONS || ''} --use-system-ca`.trim(),
  };

  console.log('\n=== Building landing (static export) ===');
  installPackages('apps/landing');
  const buildStartedAt = Date.now();
  run('npm --prefix apps/landing run build', { env: landingBuild() });
  if (!DRY_RUN) {
    assertFreshExport(path.join(ROOT, outDir), buildStartedAt);
    placeConverter(path.join(ROOT, outDir), false);
    // NOTE: no localhost guard here, as in deployWeb — the landing is a
    // marketing/docs site that intentionally shows `http://localhost:4000` in
    // its SDK code examples. The guard is for the dashboard, whose wired API
    // base must never be localhost.
  }

  // `pages deploy` does not auto-create the project. Create it once (idempotent);
  // a re-run just errors with "already exists", which we ignore.
  console.log('\n=== Ensuring Cloudflare Pages project exists ===');
  try {
    run(`npx --yes wrangler pages project create ${project} --production-branch=main`, { env: cfEnv });
  } catch {
    console.log('  (create skipped — project already exists)');
  }

  console.log('\n=== Deploying landing to Cloudflare Pages ===');
  run(`npx --yes wrangler pages deploy ${outDir} --project-name=${project} --branch=main --commit-dirty=true`, { env: cfEnv });
  console.log(`\n  Landing deployed → https://${project}.pages.dev`);
}

// ── The targets ───────────────────────────────────────────────────────────
async function deployAll() {
  // Asked for now, not after a build of a quarter of an hour, or a new server.
  sharedHost.envFileBody({ ...serverSettings(), POSTGRES_PASSWORD: env('POSTGRES_PASSWORD') });
  Object.keys(LITEGEN_AI).filter((key) => !(SHARED && key === 'DROPLET_NAME')).forEach(instance);
  if (proxyBuild() === 'ghcr') required('GHCR_TOKEN');
  required('CLOUDFLARE_API_TOKEN');
  required('CLOUDFLARE_ACCOUNT_ID');
  if (!SHARED) await provision();
  await deployProxy();
  await deployWeb();
  await deployLanding();
}

async function main() {
  const { target } = ARGS;
  if (DRY_RUN) console.log('▷ DRY RUN — no real API/SSH/registry calls will be made.\n');
  if (target !== 'all') console.log(`Deploying: ${target} → ${TARGETS[target]}`);
  await { provision, proxy: deployProxy, web: deployWeb, landing: deployLanding, all: deployAll }[target]();
}

main().catch((err) => { console.error('\n✖ Deploy failed:', err.message); process.exit(1); });
