'use strict';

// A stand-in for the docker CLI, so the generated shell scripts run for real under
// sh and dash. It models the daemon rules those scripts depend on, including that
// `docker image rm <tag>` on a multi-tagged image only untags it, even when a
// container is using that image.

const fs = require('fs');
const path = require('path');

const STATE = process.env.FAKE_DOCKER_STATE;
const state = JSON.parse(fs.readFileSync(STATE, 'utf8'));
const save = () => fs.writeFileSync(STATE, JSON.stringify(state));
const args = process.argv.slice(2);
state.calls.push(args);

const repoOf = (ref) => ref.replace(/@.*$/, '').replace(/:[^/:]*$/, '');
const refsOf = (img) => [...img.tags, ...img.digests];
const byId = (id) => state.images.find((img) => img.id === id);
const fail = (msg) => { save(); process.stderr.write(`${msg}\n`); process.exit(1); };

function imageRm(refs) {
  let failed = false;
  for (const ref of refs) {
    const img = state.images.find((i) => refsOf(i).includes(ref));
    if (!img) { failed = true; continue; }
    const used = state.containers.some((c) => c.image === img.id);
    if (used && refsOf(img).length === 1) { failed = true; continue; }
    img.tags = img.tags.filter((t) => t !== ref);
    img.digests = img.digests.filter((d) => d !== ref);
    if (refsOf(img).length === 0) state.images = state.images.filter((i) => i !== img);
  }
  return failed;
}

const read = (file) => (fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : null);
// What Caddy would read and serve at this moment, through the real import path or mount.
const site = () => ({ siteFile: read(process.env.FAKE_SITE_FILE), site: fs.readdirSync(path.dirname(process.env.FAKE_SITE_FILE)).filter((f) => !f.startsWith('.') && !f.endsWith('.prev')).sort() });

// `caddy validate` and `caddy reload`, in the edge container or in a stack's own.
function caddy(verb) {
  state.seen.push({ verb, ...site() });
  if (state.failOn === verb) return fail(`caddy ${verb}: failed`);
  if (verb === 'reload' && state.notUpYet > 0) {
    state.notUpYet -= 1;
    return fail('caddy reload: dial tcp 127.0.0.1:2019: connect: connection refused');
  }
  return '';
}

// Compose tells each step as it takes it, and ends there when nobody reads it any more.
const tell = (step) => { try { fs.writeSync(2, ` ${step}\n`); } catch { save(); process.exit(141); } };

// `failOn` 'up' fails an `up` once, before it has touched a container.
const refusesUp = () => { if (state.failOn !== 'up') return false; state.failOn = null; return true; };

// `up` of a whole stack: when litegen's image has changed, Compose makes the new container, takes the
// old one away and only then starts the new one. 'up-created' fails between the last two, 'up-ran' after them.
function upStack(what) {
  const image = /^LITEGEN_IMAGE='?([^'\n]*)/m.exec(fs.readFileSync('.env', 'utf8'))[1];
  state.seen.push({ verb: 'up', what, image });
  if (refusesUp()) return fail('network edge declared as external, but could not be found');
  const failing = state.failOn;
  const there = state.containers.find((c) => c.service === 'litegen');
  if (there?.image === image) there.state = 'running';
  else {
    const made = { id: `c${state.calls.length}`, image, service: 'litegen', state: 'created' };
    state.containers = [...state.containers.filter((c) => c !== there), made];
    tell('Container litegen-litegen-1  Recreated');
    if (failing !== 'up-created') made.state = 'running';
  }
  if (!/^up-/.test(failing)) return '';
  state.failOn = null;
  return fail('dependency failed to start: container litegen-db-1 is unhealthy');
}

function compose(rest) {
  while (['--env-file', '-f', '-p'].includes(rest[0])) rest = rest.slice(2);
  const [verb, ...what] = rest;
  if (verb === 'up' && what.includes('db')) return '';
  if (verb === 'up' && !what.includes('web')) return upStack(what);
  if (verb === 'up') {
    state.seen.push({ verb: 'up', what, webCompose: read('docker-compose.web.yml'), ...site() });
    if (refusesUp()) return fail('Bind for 0.0.0.0:80 failed: port is already allocated');
    state.web = { compose: read('docker-compose.web.yml'), state: 'created' };
    tell('Container litegen-web-1  Recreated');
    state.web.state = 'running';
    return '';
  }
  if (verb === 'rm' || verb === 'logs') { state.seen.push({ verb, what }); return ''; }
  if (verb === 'config') return `{"env":${JSON.stringify(read('.env'))}}`;
  const command = what.filter((a) => !['-T', '--rm', '--no-deps'].includes(a));
  if (['run', 'exec'].includes(verb) && command[0] === 'web' && command[1] === 'caddy') return caddy(command[2]);
  if (verb === 'stop') { state.containers.find((c) => c.service === command[0]).state = 'exited'; return ''; }
  if (verb === 'exec' && command[0] === 'litegen') return state.containers.some((c) => c.service === 'litegen' && c.state === 'running') ? '{"status":"ok"}\n' : fail('service "litegen" is not running');
  if (verb === 'exec' && command[0] === 'db' && ['dropdb', 'createdb', 'pg_restore'].includes(command[1])) {
    state.seen.push({ verb: command[1], ...(command[1] === 'pg_restore' ? { dump: fs.readFileSync(0, 'utf8') } : {}) });
    return '';
  }
  if (verb === 'exec' && command[0] === 'db' && command[1] === 'pg_dump') {
    if (state.failOn === 'pg_dump') {
      fs.writeSync(1, 'half a du');
      return fail('pg_dump: error: could not read from the server');
    }
    return `dump of ${command.slice(2).join(' ')}`;
  }
  return fail(`fake docker: unexpected compose command: ${rest.join(' ')}`);
}

function main() {
  if (args[0] === 'compose') return compose(args.slice(1));
  if (args[0] === 'volume' && args[1] === 'ls' && args[2] === '-q') {
    if (state.failOn === 'volume') return fail('Cannot connect to the Docker daemon');
    return state.volumes.map((v) => `${v}\n`).join('');
  }
  if (args[0] === 'ps' && args[1] === '-aq') {
    return state.containers.map((c) => `${c.id}\n`).join('');
  }
  if (args[0] === 'ps' && args[1] === '-a' && args.at(-1) === '{{.ID}} {{.State}}') {
    const service = args.find((a) => a.startsWith('label=com.docker.compose.service=')).split('=').pop();
    return state.containers.filter((c) => c.service === service).map((c) => `${c.id} ${c.state}\n`).join('');
  }
  if (args[0] === 'inspect' && args[1] === '--format' && args[2] === '{{.Image}}') {
    return args.slice(3).map((id) => `${state.containers.find((c) => c.id === id).image}\n`).join('');
  }
  if (args[0] === 'image' && args[1] === 'ls') {
    const [repo] = args.slice(args.indexOf('--format') + 2);
    return state.images
      .flatMap((img) => (repo ? img.tags.filter((t) => repoOf(t) === repo) : [img.tags]).map(() => `${img.id}\n`))
      .join('');
  }
  if (args[0] === 'image' && args[1] === 'inspect' && args[3] === '{{.Id}}') {
    const img = state.images.find((i) => refsOf(i).includes(args[4]));
    return img ? `${img.id}\n` : fail(`Error response from daemon: No such image: ${args[4]}`);
  }
  if (args[0] === 'image' && args[1] === 'inspect' && args[3] === '{{.Id}} {{.Created}}') {
    return args.slice(4).map((id) => `${id} ${byId(id).created}\n`).join('');
  }
  if (args[0] === 'image' && args[1] === 'inspect' && args[3].startsWith('{{range .RepoTags}}')) {
    return refsOf(byId(args[4])).map((ref) => `${ref}\n`).join('');
  }
  if (args[0] === 'pull') {
    if (!(state.registry || []).includes(args[1])) return fail('Error response from daemon: manifest unknown');
    state.images.push({ id: `sha256:${args[1]}`, tags: [args[1]], digests: [] });
    return '';
  }
  if (args[0] === 'image' && args[1] === 'rm') {
    if (imageRm(args.slice(2))) fail('conflict: unable to remove reference');
    return '';
  }
  // Without `-a`, only the images that have no name.
  if (args.join(' ') === 'image prune -f --filter until=168h') {
    state.images = state.images.filter((img) => refsOf(img).length);
    return '';
  }
  if (args[0] === 'exec' && args[1] === 'edge-caddy-1' && args[2] === 'caddy') return caddy(args[3]);
  return fail(`fake docker: unexpected command: ${args.join(' ')}`);
}

const out = main();
save();
if (out) process.stdout.write(out);
