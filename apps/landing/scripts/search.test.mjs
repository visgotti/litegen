/**
 * The reference's search: by words, over what a row says of itself. The counts
 * are the catalog's, so they are compared with what the rows are, not fixed.
 */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { MODELS } from '../src/config/models.generated.ts';
import { buildApiModel } from '../src/lib/openapi.ts';
import { endpointText, finder, modelText } from '../src/lib/search.ts';

const read = (path) => JSON.parse(readFileSync(new URL(`../${path}`, import.meta.url), 'utf8'));
const brands = Object.fromEntries(read('src/config/providers.json').map((p) => [p.id, p.name]));
const found = (query, locale = 'en') => {
  const { modality } = read(`messages/${locale}.json`).reference;
  const finds = finder(query);
  return MODELS.filter((m) => finds(modelText(m, brands[m.provider], (key) => modality[key.split('.').at(-1)]))).map((m) => m.id);
};
const doing = (...kinds) => MODELS.filter((m) => m.modalities.some((k) => kinds.includes(k))).map((m) => m.id);

test('a model is found by what it does, in the words of its badge or a person\'s', () => {
  for (const [query, kind] of [['text to video', 'textToVideo'], ['text→video', 'textToVideo'], ['image to 3d', 'imageTo3d'], ['Image To Video', 'imageToVideo']]) {
    const rows = found(query);
    for (const id of doing(kind)) assert.ok(rows.includes(id), `"${query}" misses ${id}`);
    assert.ok(rows.length < MODELS.length / 2, `"${query}" finds ${rows.length}`);
  }
  for (const id of doing('textToVideo')) assert.ok(found('texto a video', 'es').includes(id), id);
});

test('its maker and its name go together, in any order', () => {
  const only = (query, holds) => {
    const rows = found(query);
    assert.ok(rows.length > 0, `"${query}" finds nothing`);
    assert.deepEqual(rows.filter((id) => !holds(id)), [], query);
  };
  only('black forest labs', (id) => MODELS.find((m) => m.id === id).provider === 'bfl' || /flux/i.test(id));
  only('kling 4k', (id) => id.includes('4k') && id.includes('kling'));
  only('veo fal', (id) => id.startsWith('fal/') && id.includes('veo'));
  only('runway gen4', (id) => id.includes('gen4') || id.includes('gen-4'));
  assert.ok(found('openai image').includes('openai/gpt-image-2.6-flare'));
  assert.deepEqual(found('fal/flux-schnell').slice(0, 1), ['fal/flux-schnell']);
});

test('nothing typed finds everything, and words nobody has find nothing', () => {
  assert.equal(found('').length, MODELS.length);
  assert.equal(found('  ').length, MODELS.length);
  assert.deepEqual(found('text to video zzz'), []);
});

test('an operation is found by what it does, what it takes and what its group is for', () => {
  const rows = buildApiModel(read('public/openapi.json')).groups.flatMap((g) => g.endpoints.map((e) => [`${e.method} ${e.path}`, endpointText(e, g)]));
  const paths = (query) => rows.filter(([, text]) => finder(query)(text)).map(([row]) => row);
  assert.ok(paths('create key').includes('post /v1/keys'));
  assert.ok(paths('reference_images').includes('post /v1/images/generations'));
  // By its name, which is also what a client generated from the document calls it, and the words people have for it.
  for (const [query, row] of [
    ['generate video', 'post /v1/videos/generations'],
    ['generate a 3d model', 'post /v1/models3d/generations'],
    ['create image', 'post /v1/images/generations'],
    ['make a video', 'post /v1/videos/generations'],
    ['list models', 'get /v1/models'],
    ['list_models', 'get /v1/models'],
    ['video status', 'get /v1/videos/{id}'],
    ['job status', 'get /v1/videos/{id}'],
    ['job status', 'get /v1/models3d/{id}'],
  ]) assert.ok(paths(query).includes(row), `"${query}" misses ${row}: ${paths(query).join(', ')}`);
  assert.ok(paths('create').length < rows.length / 3, `"create" finds ${paths('create').length}`);
  // Only the group says what these are for.
  assert.ok(paths('mcp').some((row) => row.includes('/v1/oauth/')), paths('mcp').join(' '));
  assert.ok(paths('post models3d').length < rows.length / 4);
});
