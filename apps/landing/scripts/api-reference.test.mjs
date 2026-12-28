// The REST reference is built from public/openapi.json, which holds no
// examples: what its commands send comes from src/lib/request-examples.ts.
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import test from 'node:test';

import { blocksOf } from '../src/lib/markup.ts';
import { buildApiModel } from '../src/lib/openapi.ts';
import { REQUEST_EXAMPLES } from '../src/lib/request-examples.ts';

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');
const spec = JSON.parse(read('public/openapi.json'));
const endpoints = buildApiModel(spec, REQUEST_EXAMPLES).groups.flatMap((g) => g.endpoints);
const at = (method, path) => endpoints.find((e) => e.method === method && e.path === path) ?? assert.fail(`no ${method} ${path}`);

const resolve = (schema) => (schema?.$ref ? resolve(spec.components.schemas[schema.$ref.split('/').pop()]) : schema);
/** An object schema's own and inherited properties, and the ones it requires. */
function shape(schema) {
  const s = resolve(schema);
  const parts = (s.allOf ?? []).map(shape);
  return {
    properties: Object.assign({}, ...parts.map((p) => p.properties), s.properties),
    required: [...parts.flatMap((p) => p.required), ...(s.required ?? [])],
    open: Boolean(s.additionalProperties),
  };
}
/** What is wrong with a value, by its schema: a list of `path: problem`. */
function problems(schema, value, at) {
  const s = resolve(schema);
  if (s.oneOf) return s.oneOf.some((v) => !problems(v, value, at).length) ? [] : [`${at}: fits no variant`];
  if (s.enum) return s.enum.includes(value) ? [] : [`${at}: ${value} is not one of ${s.enum}`];
  if (s.properties || s.allOf) {
    if (typeof value !== 'object' || value === null) return [`${at}: is not an object`];
    const { properties, required, open } = shape(s);
    return [
      ...required.filter((k) => !(k in value)).map((k) => `${at}: lacks ${k}`),
      ...Object.entries(value).flatMap(([k, v]) => (properties[k] ? problems(properties[k], v, `${at}.${k}`) : open ? [] : [`${at}: has no ${k}`])),
    ];
  }
  const types = [s.type ?? []].flat();
  const actual = Array.isArray(value) ? 'array' : Number.isInteger(value) ? 'integer' : typeof value;
  // In a form, a file: one stands for a list of them too.
  if (actual === 'string' && value.startsWith('@') && [s, s.items].some((one) => one?.format === 'binary')) return [];
  if (types.length && !types.includes(actual) && !(actual === 'integer' && types.includes('number'))) return [`${at}: is ${actual}, not ${types}`];
  if (actual === 'array' && s.items) return value.flatMap((v, i) => problems(s.items, v, `${at}[${i}]`));
  return [];
}

test('every body has an example of its own, and each fits its schema', () => {
  const contents = Object.values(spec.paths).flatMap((item) => Object.values(item)).flatMap((op) => op.requestBody?.content ?? []);
  const bodies = contents.flatMap((content) => (content['application/json'] ?? content['multipart/form-data'])?.schema ?? []);
  // One that may be left out is "null, or this".
  const names = [...new Set(bodies.map((s) => (s.$ref ?? s.oneOf.find((variant) => variant.$ref).$ref).split('/').pop()))].sort();
  assert.ok(names.length > 30, `read ${names.length}`);
  assert.deepEqual(names.filter((n) => !(n in REQUEST_EXAMPLES)), [], 'add one to src/lib/request-examples.ts');
  assert.deepEqual(Object.keys(REQUEST_EXAMPLES).filter((n) => !names.includes(n)), [], 'no route takes these any more');
  assert.deepEqual(names.flatMap((n) => problems({ $ref: `#/components/schemas/${n}` }, REQUEST_EXAMPLES[n], n)), []);
});

test('the models the examples name are in the catalog', () => {
  const catalog = read('src/config/models.generated.ts');
  // ModelSchema is what an operator adds, so its id is nobody's yet.
  const ids = JSON.stringify({ ...REQUEST_EXAMPLES, ModelSchema: null }).match(/"(?:openai|runway|fal|meshy)\/[\w.-]+"/g);
  assert.ok(ids.length >= 4);
  assert.deepEqual(ids.filter((id) => !catalog.includes(id)), []);
});

test('no command holds a placeholder a server would take literally', () => {
  const fake = endpoints.filter((e) => /"string"|: 0[,\n]|: null/.test(e.curl)).map((e) => `${e.method} ${e.path}`);
  assert.deepEqual(fake, []);
  assert.match(at('post', '/v1/images/generations').curl, /-H "Content-Type: application\/json" \\\n {2}-d '\{\n {4}"model": "openai\//);
});

test('a body of bytes is sent from a file', () => {
  assert.match(at('post', '/v1/utils/models3d/convert').curl, /--data-binary @fox\.glb/);
  assert.match(at('put', '/v1/uploads/{id}').curl, /-T photo\.png/);
  assert.match(at('put', '/v1/uploads/{id}').curl, /"https:\/\/your-litegen-host\/v1\/uploads\/\{id\}\?owner=/);
  assert.doesNotMatch(at('put', '/v1/uploads/{id}').curl, /Authorization/, 'the link is the permission');
});

test('a form is sent as one: a field an option, a file from its file', () => {
  const form = { required: ['prompt', 'image'], properties: { image: { type: 'array', items: { type: 'string', format: 'binary' } }, prompt: { type: 'string' }, size: { type: 'string' } } };
  const body = { requestBody: { content: { 'multipart/form-data': { schema: { $ref: '#/components/schemas/EditForm' } } } } };
  const made = (examples) => buildApiModel({ security: [{ api_key: [] }], paths: { '/v1/things': { post: body } }, components: { schemas: { EditForm: form } } }, examples).groups[0].endpoints[0].curl;
  // curl writes the Content-Type of a form, with its boundary.
  assert.equal(made({}), 'curl -X POST "https://your-litegen-host/v1/things" \\\n  -H "Authorization: Bearer $LITEGEN_API_KEY" \\\n  -F "image=@<file>" \\\n  -F "prompt=<prompt>"');
  assert.match(made({ EditForm: { image: '@fox.png', prompt: 'make it night' } }), / {2}-F "image=@fox\.png" \\\n {2}-F "prompt=make it night"$/);
});

test('a command goes to the route it stands under, its address in quotes where a shell would cut it', () => {
  const wrong = endpoints.filter(({ method, path, curl }) => {
    const pattern = path.replace(/[.]/g, '\\.').replace(/\{[^}]+\}/g, '[^/?"\\s]+');
    const bare = curl.replace(/"[^"]*"|'[^']*'/g, '');
    const verb = curl.match(/-X (\w+)/)?.[1] ?? (/ -T /.test(curl) ? 'PUT' : /--data-binary /.test(curl) ? 'POST' : 'GET');
    return !new RegExp(`your-litegen-host${pattern}(?:[?"\\s]|$)`).test(curl) || /[?&]/.test(bare) || verb !== method.toUpperCase();
  });
  assert.deepEqual(wrong.map((e) => `${e.method} ${e.path}: ${e.curl}`), []);
});

test('header parameters are listed with the others', () => {
  const listed = (method, path) => at(method, path).params.filter((p) => p.in === 'header').map((p) => p.name);
  assert.ok(listed('post', '/v1/images/generations').includes('Idempotency-Key'));
  for (const [path, item] of Object.entries(spec.paths)) {
    for (const [method, op] of Object.entries(item)) {
      const documented = (op.parameters ?? []).filter((p) => p.in === 'header').map((p) => p.name);
      if (documented.length) assert.deepEqual(listed(method, path), documented, `${method} ${path}`);
    }
  }
});

/** A document with one operation at /v1/things, for what the real one may not have. */
const one = (op, more = {}) => buildApiModel({ security: [{ api_key: [] }, { session: [] }], paths: { '/v1/things': op }, ...more }).groups[0].endpoints[0];

test('what a parameter or a field may be is said beside it, wherever the document has it', () => {
  const Size = { type: 'string', description: 'A size.', enum: ['s', 'm'] };
  const Box = { type: 'object', required: ['w'], properties: { w: { type: 'integer', minimum: 1 }, h: { type: 'integer' } } };
  const components = { schemas: { Size, Box, Dot: { type: 'object', properties: { at: {} } } } };
  const ref = (name, more) => ({ $ref: `#/components/schemas/${name}`, ...more });
  // As the document writes each: its own values, a type's, "null or one of these", a list of them, either of two kinds.
  const shapes = {
    own: { type: 'string', enum: ['a', 'b'] },
    named: ref('Size', { description: 'How large.' }),
    maybe: { oneOf: [{ type: 'null' }, ref('Size')], description: 'How large, if any.' },
    mayBeNull: { type: ['integer', 'null'], enum: [1, 2, null], default: 2 },
    several: { type: 'array', items: ref('Size') },
    either: { oneOf: [{ type: 'array', items: { type: 'string', enum: ['read'] } }, { type: 'string' }] },
    many: { type: 'array', items: { oneOf: [ref('Box'), ref('Dot')] } },
    box: { oneOf: [{ type: 'null' }, ref('Box')] },
    level: { oneOf: [{ type: 'null' }, { type: 'number', minimum: 0, maximum: 1 }] },
    any: {},
  };
  const said = ({ name, type, enumValues, constraint, default: given, description }) => [name, type, enumValues, constraint, given, description];
  const want = [
    ['own', 'string', ['a', 'b'], undefined, undefined, undefined],
    ['named', 'string', ['s', 'm'], undefined, undefined, 'How large.'],
    ['maybe', 'string | null', ['s', 'm'], undefined, undefined, 'How large, if any.'],
    ['mayBeNull', 'integer | null', ['1', '2'], undefined, '2', undefined],
    ['several', 'string[]', ['s', 'm'], undefined, undefined, undefined],
    ['either', 'string[] | string', ['read'], undefined, undefined, undefined],
    ['many', '(Box | Dot)[]', undefined, undefined, undefined, undefined],
    ['box', 'Box | null', undefined, undefined, undefined, undefined],
    ['level', 'number | null', undefined, '0–1', undefined, undefined],
    ['any', 'any', undefined, undefined, undefined, undefined],
  ];
  const parameters = Object.entries(shapes).map(([name, schema]) => ({ name, in: 'query', schema, description: schema.description }));
  assert.deepEqual(one({ get: { parameters } }, { components }).params.map(said), want);
  const body = { content: { 'application/json': { schema: { properties: shapes } } } };
  const { bodyFields } = one({ post: { requestBody: body } }, { components });
  assert.deepEqual(bodyFields.map(said).sort(), [...want].sort());
  // What is in an object that may be left out, too.
  assert.deepEqual(bodyFields.find((f) => f.name === 'box').fields.map((f) => [f.name, f.required, f.constraint]), [['w', true, '≥ 1'], ['h', false, undefined]]);

  // In the document itself: nothing is called `any` that has a kind, and each parameter that is one of a list says of which.
  const every = (fields = []) => fields.flatMap((f) => [f, ...every(f.fields)]);
  const shown = endpoints.flatMap((e) => [...e.params, ...every(e.bodyFields)]);
  assert.deepEqual(shown.filter((f) => /\bany \| null|null \|/.test(f.type)).map((f) => f.name), []);
  const values = (method, path, name) => at(method, path).params.find((p) => p.name === name).enumValues;
  assert.ok(values('get', '/v1/spend/report', 'group_by').includes('end_user'));
  assert.ok(values('get', '/v1/logs', 'status').includes('failed'));
  assert.ok(values('post', '/v1/utils/models3d/convert', 'to').includes('stl'));
  const listed = Object.entries(spec.paths).flatMap(([path, item]) => Object.entries(item).flatMap(([method, op]) => (op.parameters ?? []).filter((p) => resolve(p.schema)?.enum).map((p) => [method, path, p.name])));
  assert.ok(listed.length >= 12, `${listed.length}`);
  assert.deepEqual(listed.filter(([method, path, name]) => !values(method, path, name)?.length), []);
  assert.deepEqual(at('post', '/v1/images/generations').bodyFields.find((f) => f.name === 'output_format').enumValues, resolve(spec.components.schemas.ImageOutputFormat).enum);
});

test("an operation's text is shown whole: a sentence as its title, the rest with its details", () => {
  const { title, text } = one({ get: { summary: 'GET /v1/things — List the things of `one` app. Newest first.\n\nPages of 50.\nLive: `curl http://localhost:4000/v1/things`', description: 'More of it.' } });
  assert.equal(title, 'List the things of `one` app');
  assert.equal(text, 'Newest first.\n\nPages of 50.\n\nMore of it.');
  assert.deepEqual([one({ get: { summary: 'list things' } }).title, one({ get: { summary: 'List things' } }).text, one({ get: {} }).title], ['List things', undefined, 'GET /v1/things']);

  // Nothing of any of them is lost, but for the command, which the example shows.
  const words = (t) => t.replace(/Live: `curl[^`]*`/g, '').toLowerCase().match(/[\w/{}-]+/g) ?? [];
  const lost = Object.entries(spec.paths).flatMap(([path, item]) => Object.entries(item).filter(([, op]) => op.responses).flatMap(([method, op]) => {
    const { title, text = '' } = at(method, path);
    const shown = words(`${title}. ${text}`);
    // It begins with `METHOD /path — `, which its row says anyway.
    return words(`${op.summary.replace(/^[A-Z]+\s+\S+\s*(?:—\s+)?/, '')}\n${op.description ?? ''}`).filter((word) => !shown.includes(word)).map((word) => `${method} ${path}: ${word}`);
  }));
  assert.deepEqual(lost, []);
  assert.deepEqual(endpoints.filter((e) => !e.title.trim() || /Live: `/.test(`${e.title}${e.text ?? ''}`)).map((e) => e.path), []);
});

test('what has to be sent comes first, then what the example sends', () => {
  const names = at('post', '/v1/images/generations').bodyFields.map((f) => f.name);
  assert.deepEqual(names.slice(0, 2), ['model', 'prompt']);
  assert.deepEqual([...names.slice(2)].sort(), names.slice(2), 'the rest by name');
  const { bodyFields } = one({ post: { requestBody: { content: { 'application/json': { schema: { $ref: '#/components/schemas/Thing' } } } } } }, {
    components: { schemas: { Thing: { example: { note: 'x' }, required: ['size'], properties: { alpha: {}, inner: { required: ['b'], properties: { a: {}, b: {} } }, note: {}, size: {} } } } },
  });
  assert.deepEqual(bodyFields.map((f) => f.name), ['size', 'note', 'alpha', 'inner']);
  assert.deepEqual(bodyFields[3].fields.map((f) => f.name), ['b', 'a']);
});

test('a command carries what its route takes: a key, the master key, a sign-in, or nothing', () => {
  const session = [{ session: [] }];
  assert.deepEqual([one({ get: {} }).auth, one({ get: { security: session } }).auth, one({ get: { security: [] } }).auth], ['key', 'session', 'none']);
  assert.match(one({ get: {} }).curl, /-H "Authorization: Bearer \$LITEGEN_API_KEY"/);
  assert.doesNotMatch(one({ get: { security: [] } }).curl, /Authorization|litegen_session/);
  const read = one({ get: { security: session } }).curl;
  assert.match(read, /-b "litegen_session=\$LITEGEN_SESSION"/);
  assert.doesNotMatch(read, /Authorization|CSRF/);
  // The master key where no API key will do, in an operation's own command as well.
  const operator = [{ master_key: [] }, { session: [] }];
  const live = 'Live: `curl https://app.litegen.ai/api/v1/things -H "Authorization: Bearer sk_live_..."`';
  for (const op of [{ security: operator }, { security: operator, summary: live }]) {
    const { auth, curl } = one({ get: op });
    assert.equal(auth, 'master');
    assert.match(curl, /-H "Authorization: Bearer \$LITEGEN__MASTER_KEY"/);
    assert.doesNotMatch(curl, /LITEGEN_API_KEY|sk_live/);
  }
  assert.match(one({ get: { summary: live } }).curl, /Bearer \$LITEGEN_API_KEY"/);
  // What changes something says the token of the sign-in too.
  assert.match(one({ post: { security: session } }).curl, /-b "litegen_session=\$LITEGEN_SESSION" \\\n {2}-H "X-CSRF-Token: \$CSRF_TOKEN"/);

  // In the document, as the server marks them: what refuses every key shows none.
  const takes = (e, scheme) => (spec.paths[e.path][e.method].security ?? spec.security).some((way) => scheme in way);
  assert.deepEqual(endpoints.filter((e) => e.auth !== 'none' && takes(e, 'api_key') !== (e.auth === 'key')).map((e) => `${e.method} ${e.path}: ${e.auth}`), []);
  assert.deepEqual(endpoints.filter((e) => /LITEGEN_API_KEY/.test(e.curl) && e.auth !== 'key').map((e) => e.curl), []);

  const open = Object.entries(spec.paths).flatMap(([path, item]) => Object.entries(item).filter(([, op]) => op.security?.length === 0).map(([method]) => at(method, path)));
  assert.ok(open.length >= 10, `${open.length}`);
  assert.deepEqual(open.filter((e) => e.auth !== 'none' || /Authorization/.test(e.curl)).map((e) => `${e.method} ${e.path}`), []);
});

test("a text's marks are read: code, stress, lists, paragraphs, and a guide's name as a link to it", () => {
  assert.deepEqual(blocksOf('Send `"auto"`, or\nnothing (docs/uploads.md).\n\n**Not** *yet*: `a*b`.'), [
    { kind: 'p', pieces: [{ kind: 'text', text: 'Send ' }, { kind: 'code', text: '"auto"' }, { kind: 'text', text: ', or nothing (' }, { kind: 'guide', text: 'docs/uploads.md' }, { kind: 'text', text: ').' }] },
    { kind: 'p', pieces: [{ kind: 'strong', text: 'Not' }, { kind: 'text', text: ' ' }, { kind: 'em', text: 'yet' }, { kind: 'text', text: ': ' }, { kind: 'code', text: 'a*b' }, { kind: 'text', text: '.' }] },
  ]);
  assert.deepEqual(blocksOf('One of:\n- `a`\n- b and\n  more\nThen this.'), [
    { kind: 'p', pieces: [{ kind: 'text', text: 'One of:' }] },
    { kind: 'ul', items: [[{ kind: 'code', text: 'a' }], [{ kind: 'text', text: 'b and more' }]] },
    { kind: 'p', pieces: [{ kind: 'text', text: 'Then this.' }] },
  ]);
  assert.deepEqual(blocksOf('**`GET /v1/models/{id}`** has it'), [{ kind: 'p', pieces: [{ kind: 'code', text: 'GET /v1/models/{id}' }, { kind: 'text', text: ' has it' }] }]);
  assert.deepEqual(blocksOf('3 * 4 * 5 and an odd ` mark'), [{ kind: 'p', pieces: [{ kind: 'text', text: '3 * 4 * 5 and an odd ` mark' }] }]);

  // In the whole document no mark is left standing, and every guide named is there.
  const pieces = endpoints.flatMap((e) => [e.text, ...e.params.map((p) => p.description), ...e.responses.map((r) => r.description)]).filter(Boolean)
    .flatMap(blocksOf).flatMap((b) => (b.kind === 'p' ? [b.pieces] : b.items)).flat();
  assert.deepEqual(pieces.filter((p) => p.kind === 'text' && /`|\*\*|docs\/\w+\.md/.test(p.text)), []);
  const guides = pieces.filter((p) => p.kind === 'guide').map((p) => p.text);
  assert.ok(guides.length > 5);
  assert.deepEqual([...new Set(guides)].filter((path) => !existsSync(new URL(`../../../${path.split('#')[0]}`, import.meta.url))), []);
});

test("the page's fixed words are translated", () => {
  const page = read('src/components/ApiReference.tsx');
  assert.doesNotMatch(page, />(?:required|optional|default)\b/);
});
