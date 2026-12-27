'use strict';

// Preloaded with `node --require` so the REAL deploy.js runs against fakes at its
// external edges only: the SSH connection, local processes (docker, npm, tar, git),
// the network and the clock. Every remote command is recorded to FAKE_EDGE_LOG.
// Nothing here can reach a server or a registry.

const { EventEmitter } = require('events');
const Module = require('module');
const childProcess = require('child_process');
const fs = require('fs');
const net = require('net');
const path = require('path');

const LOG = process.env.FAKE_EDGE_LOG;
if (!LOG) throw new Error('fake-edge: FAKE_EDGE_LOG is required');
const scenario = JSON.parse(process.env.FAKE_EDGE_SCENARIO || '{}');

const FAKE_SHA = '0123456789abcdef0123456789abcdef01234567';
const FAKE_NOW = Date.parse('2026-01-15T12:00:00.000Z');

const record = (entry) => fs.appendFileSync(LOG, `${JSON.stringify(entry)}\n`);

const servicesOf = ({ POSTGRES_PASSWORD, ...litegen }) => ({ db: { environment: { POSTGRES_PASSWORD } }, litegen: { environment: litegen } });

function respond(cmd) {
  const ok = (stdout = '') => ({ code: 0, stdout, stderr: '' });
  const fail = (stderr = '') => ({ code: 1, stdout: '', stderr });
  // Anchored: the compose file written over SSH also mentions /health/live.
  if (/\/health\/live( >\/dev\/null)?$/.test(cmd)) return scenario.healthFails ? fail() : ok();
  if (cmd.startsWith('docker image inspect')) return ok((scenario.imagesBuilt || []).some((image) => cmd.includes(`${image} `)) ? 'yes' : 'no');
  // `pgrep -f` looks for its pattern in the whole command line of each process.
  if (cmd.startsWith('pgrep')) return ok((scenario.processes || []).some((line) => new RegExp(/-f "([^"]*)"/.exec(cmd)[1]).test(line)) ? 'yes' : 'no');
  if (cmd.startsWith('cat ') && cmd.includes('build.status')) return ok('0');
  if (cmd.endsWith(' /app/litegen --version')) return scenario.runs ? ok(`${scenario.runs}\n`) : fail('unknown argument --version');
  if (cmd.startsWith('df ')) return ok(scenario.space);
  if (/ sh backup\.sh /.test(cmd)) return scenario.backupFails ? fail('pg_dump: error: connection to server failed') : ok('Backed the database up');
  if (cmd.includes('docker volume ls')) return ok((scenario.volumes || []).join('\n'));
  // What Compose makes of the files the stack runs with. It prints a $ as $$.
  if (cmd.includes('config --format json')) return ok(scenario.runsWith ? JSON.stringify({ services: servicesOf(scenario.runsWith) }).replaceAll('$', '$$$$') : '');
  return ok();
}

// ssh2 calls `hostVerifier` with the raw key, once a connection, and accepts any
// key when there is none. Refused, the connection fails with these words.
class FakeNodeSSH {
  async connect(cfg) {
    const hostKey = Buffer.from(scenario.hostKey || 'the host key');
    if (cfg.hostVerifier && cfg.hostVerifier(hostKey) !== true) {
      record({ type: 'refused', host: cfg.host });
      throw new Error('Host denied (verification failed)');
    }
    record({ type: 'connect', host: cfg.host, verified: Boolean(cfg.hostVerifier) });
  }
  async execCommand(cmd, options = {}) {
    record({ type: 'exec', cmd, ...(options.stdin === undefined ? {} : { stdin: options.stdin }) });
    if (cmd.startsWith('df ') && !scenario.space) throw new Error('Not connected to server');
    // Killed, or its connection closed before it ended: node-ssh then knows no exit code.
    if (scenario.unfinished && cmd.includes(scenario.unfinished)) return { code: null, signal: scenario.killed ? 'KILL' : null, stdout: '', stderr: '' };
    return respond(cmd);
  }
  // `putFails` is all that SFTP says of it. `space`: what `df` answers; without it the connection is gone.
  async putFile(local, remote) {
    record({ type: 'put', local, remote });
    if (scenario.putFails) throw new Error(scenario.putFails);
  }
  dispose() {}
}

const realLoad = Module._load;
Module._load = function load(request, ...rest) {
  if (request === 'node-ssh') {
    if (scenario.noPackages) throw Object.assign(new Error("Cannot find module 'node-ssh'"), { code: 'MODULE_NOT_FOUND' });
    return { NodeSSH: FakeNodeSSH };
  }
  return realLoad.call(this, request, ...rest);
};

childProcess.execSync = (cmd, opts = {}) => {
  record({ type: 'local', cmd, env: opts.env || process.env, ...(/^npm /.test(cmd) ? { dir: path.relative(process.cwd(), opts.cwd) } : {}) });
  if (cmd === 'git rev-parse HEAD') return `${FAKE_SHA}\n`;
  if (cmd.startsWith('git status --porcelain')) return scenario.changedFiles ? ' M litegen-core/src/main.rs\n' : '';
  const [, inFolder] = /^npm (?:--prefix (\S+) )?run build$/.exec(cmd) || [cmd, null];
  if (inFolder !== null) {
    // The build output deploy.js checks for before it ships anything.
    const built = path.join(opts.cwd, inFolder || '');
    if (path.basename(built) === 'dashboard') {
      fs.mkdirSync(path.join(built, 'dist'), { recursive: true });
    } else if (built.endsWith(path.join('apps', '3d-converter'))) {
      fs.mkdirSync(path.join(built, 'dist'), { recursive: true });
      fs.writeFileSync(path.join(built, 'dist', 'index.html'), 'the converter');
    } else if (path.basename(built) === 'landing') {
      const out = path.join(built, 'out');
      fs.mkdirSync(out, { recursive: true });
      const index = path.join(out, 'en.html');
      fs.writeFileSync(index, '<html></html>');
      const fresh = new Date(FAKE_NOW + 1000);
      fs.utimesSync(index, fresh, fresh);
    }
  }
  return opts.encoding ? '' : Buffer.alloc(0);
};
childProcess.spawnSync = () => { throw new Error('fake-edge: spawnSync is not expected'); };

// The DigitalOcean API, when a scenario lists the account's droplets.
global.fetch = async (url, init = {}) => {
  if (!scenario.droplets) throw new Error('fake-edge: network is disabled');
  const { pathname } = new URL(url);
  const method = init.method || 'GET';
  record({ type: 'api', method, path: pathname, ...(init.body ? { body: JSON.parse(init.body) } : {}) });
  const droplet = (d) => ({ status: 'active', networks: { v4: [{ type: 'public', ip_address: d.ip }] }, ...d });
  const created = { id: 99, name: 'created', ip: 'new.invalid' };
  const body = method === 'GET' && pathname.endsWith('/droplets') ? { droplets: scenario.droplets.map(droplet) }
    : method === 'POST' && pathname.endsWith('/droplets') ? { droplet: created }
      : pathname.endsWith('/droplets/99') ? { droplet: droplet(created) }
        : method === 'GET' ? { ssh_keys: [] } : { ssh_key: { fingerprint: 'fake-fingerprint' } };
  return { ok: true, status: 200, text: async () => JSON.stringify(body) };
};
net.connect = () => {
  if (!scenario.droplets) throw new Error('fake-edge: network is disabled');
  const socket = new EventEmitter();
  socket.destroy = () => {};
  setImmediate(() => socket.emit('connect'));
  return socket;
};

Date.now = () => FAKE_NOW;
const realSetTimeout = global.setTimeout;
global.setTimeout = (fn, _ms, ...args) => realSetTimeout(fn, 0, ...args);

// deploy.js cleans up its local tarballs in /tmp. The faked tar never made them,
// and a test must not delete a real deploy's files.
const isLocalTarball = (p) => String(p).startsWith('/tmp/litegen-');
const realUnlink = fs.unlinkSync;
const realRm = fs.rmSync;
fs.unlinkSync = (p) => (isLocalTarball(p) ? undefined : realUnlink(p));
fs.rmSync = (p, opts) => (isLocalTarball(p) ? undefined : realRm(p, opts));
