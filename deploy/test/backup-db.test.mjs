// scripts/backup-db.sh, run for real with stand-ins for pg_dump and sqlite3.
// Run: npm run test:deploy
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gunzipSync } from 'node:zlib';

const REPO = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
mkdirSync(join(REPO, '.artifacts'), { recursive: true });
const SANDBOX = mkdtempSync(join(REPO, '.artifacts', 'backup-db-'));
after(() => rmSync(SANDBOX, { recursive: true, force: true }));

const SECRET = 'p@ss/w%rd';
const URL = `postgres://litegen:${encodeURIComponent(SECRET)}@db.invalid:5432/litegen?sslmode=require`;

function backup(env, { fails = false } = {}) {
  const dir = mkdtempSync(join(SANDBOX, 'run-'));
  const bin = join(dir, 'bin');
  mkdirSync(bin);
  // Each says what it was given, writes half of something, and then fails or not.
  const standIn = (name, body) => { writeFileSync(join(bin, name), `#!/bin/sh\n${body}\nexit ${fails ? 1 : 0}\n`); chmodSync(join(bin, name), 0o755); };
  standIn('pg_dump', `printf '%s\\n' "$@" > "${dir}/argv"; printf '%s' "$PGPASSWORD" > "${dir}/password"; echo 'half a dump'`);
  standIn('sqlite3', `printf '%s\\n' "$@" > "${dir}/argv"; to=$(printf '%s' "$2" | sed "s/^.backup '\\(.*\\)'$/\\1/"); echo 'half a copy' > "$to"`);
  const dest = join(dir, 'backups');
  const res = spawnSync('bash', [join(REPO, 'scripts', 'backup-db.sh'), dest], { encoding: 'utf8', cwd: dir, env: { PATH: `${bin}:${process.env.PATH}`, ...env } });
  const said = (name) => (existsSync(join(dir, name)) ? readFileSync(join(dir, name), 'utf8') : null);
  return { res, dir, dest, files: existsSync(dest) ? readdirSync(dest) : [], argv: said('argv'), password: said('password') };
}

test('a Postgres backup is readable by its owner only, and its password is in no command', () => {
  const { res, dest, files, argv, password } = backup({ LITEGEN__DATABASE_URL: URL });
  assert.equal(res.status, 0, res.stderr);
  assert.equal(files.length, 1);
  assert.match(files[0], /^litegen-\d{8}T\d{6}Z\.sql\.gz$/);
  assert.equal(gunzipSync(readFileSync(join(dest, files[0]))).toString(), 'half a dump\n');
  assert.equal((statSync(join(dest, files[0])).mode & 0o777).toString(8), '600');
  assert.equal(argv, 'postgres://litegen@db.invalid:5432/litegen?sslmode=require\n');
  assert.equal(password, SECRET);
  assert.equal(res.stdout.trim(), join(dest, files[0]));
});

test('a backup that fails leaves no file that looks like one', () => {
  const postgres = backup({ LITEGEN__DATABASE_URL: URL }, { fails: true });
  assert.notEqual(postgres.res.status, 0);
  assert.deepEqual(postgres.files, []);

  const dir = mkdtempSync(join(SANDBOX, 'db-'));
  writeFileSync(join(dir, 'litegen.db'), '');
  const sqlite = backup({ LITEGEN__DATABASE_URL: `sqlite://${dir}/litegen.db?mode=rwc` }, { fails: true });
  assert.notEqual(sqlite.res.status, 0);
  assert.deepEqual(sqlite.files, []);
  const works = backup({ LITEGEN__DATABASE_URL: `sqlite://${dir}/litegen.db?mode=rwc` });
  assert.equal(works.res.status, 0, works.res.stderr);
  assert.match(works.files.join(), /^litegen-\d{8}T\d{6}Z\.sqlite$/);
});

test("a URL it can't back up is refused without printing the password in it", () => {
  const { res } = backup({ LITEGEN__DATABASE_URL: 'mysql://litegen:hunter2@db.invalid/litegen' });
  assert.equal(res.status, 3);
  assert.match(res.stderr, /mysql/);
  assert.equal(res.stderr.includes('hunter2'), false);
});

test('it backs up the database litegen uses: LITEGEN_DATABASE_URL beats LITEGEN__DATABASE_URL', () => {
  const { res, argv } = backup({ LITEGEN__DATABASE_URL: 'postgres://old.invalid/litegen', LITEGEN_DATABASE_URL: 'postgres://litegen@new.invalid/litegen' });
  assert.equal(res.status, 0, res.stderr);
  assert.equal(argv, 'postgres://litegen@new.invalid/litegen\n');
});

test('where the database\'s own program is missing, it says how to back up what runs in Docker', () => {
  const bin = mkdtempSync(join(SANDBOX, 'bare-'));
  for (const tool of ['bash', 'date', 'mkdir', 'rm', 'mv', 'gzip']) symlinkSync(spawnSync('which', [tool], { encoding: 'utf8' }).stdout.trim(), join(bin, tool));
  writeFileSync(join(bin, 'litegen.db'), '');
  for (const [url, docker] of [[URL, /docker compose exec -T db pg_dump/], [`sqlite://${bin}/litegen.db`, /docker exec litegen sqlite3/]]) {
    const dest = join(bin, 'backups');
    const res = spawnSync('bash', [join(REPO, 'scripts', 'backup-db.sh'), dest], { encoding: 'utf8', env: { PATH: bin, LITEGEN_DATABASE_URL: url } });
    assert.equal(res.status, 4, res.stderr);
    assert.match(res.stderr, docker);
    assert.equal(res.stderr.includes(SECRET), false);
    assert.deepEqual(readdirSync(dest), []);
  }
});
