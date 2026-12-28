// What a server's image is built from, and what its database is given: said in several files, which have to agree.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const REPO = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const read = (file) => readFileSync(join(REPO, file), 'utf8');
const within = (file, folder) => file === folder || file.startsWith(`${folder}/`);

test("all that the server's image is made of is sent to a server that builds it, and kept out of no build", () => {
  const server = read('Dockerfile').split(/^FROM server$/m)[0].split(/^FROM node:/m)[0];
  const copied = [...server.matchAll(/^COPY (?!--)(.+) \S+$/gm)].flatMap(([, files]) => files.split(' ')).map((file) => file.replace(/\*$/, ''));
  assert.ok(copied.includes('litegen-core/Cargo.lock') && copied.includes('models'), copied.join(' '));
  const sent = read('deploy.js').match(/^const IMAGE_FILES = \[([^\]]+)\]/m)[1].match(/'[^']+'/g).map((file) => file.slice(1, -1));
  assert.deepEqual(copied.filter((file) => !sent.some((it) => within(file, it))), [], 'IMAGE_FILES in deploy.js');
  const let_in = read('.dockerignore').split('\n').filter((line) => line.startsWith('!')).map((line) => line.slice(1).replace(/\/$/, ''));
  assert.deepEqual(copied.filter((file) => !let_in.some((it) => within(file, it))), [], '.dockerignore');
});

// Docker gives a container 64 MB of shared memory, and one report by tag over a large log takes 13 of them: the fifth at once
// failed, and so does a VACUUM beside others.
test('the database of both compose files has shared memory for several reports at once', () => {
  for (const file of ['docker-compose.yml', 'deploy/docker-compose.prod.yml']) {
    const db = read(file).split(/^  db:$/m)[1].split(/^(?:  )?\S/m)[0];
    assert.match(db, /image: postgres:/, file);
    assert.match(db, /^    shm_size: 256mb$/m, file);
  }
});

// Every Compose 2 looks at a variable inside another's default even where the other is set. One that has to be given, in there, stopped
// `docker compose up` for everybody who had done as the README says. Compose 5 doesn't, so nobody with a new one notices.
test('no compose file asks for a variable inside the default of another', () => {
  for (const file of ['docker-compose.yml', 'docker-compose.https.yml', 'deploy/docker-compose.prod.yml', 'deploy/docker-compose.shared.yml', 'deploy/docker-compose.web.yml']) {
    const inside = [...read(file).matchAll(/:?-[^\n]*?\$\{\w+:?\?[^\n]*/g)].map(([found]) => found).filter((found) => !/^-\s/.test(found));
    assert.deepEqual(inside, [], file);
  }
});
