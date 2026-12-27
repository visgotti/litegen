// Meshy — the official OpenAPI spec of API v2 (docs.meshy.ai/api/v2/openapi.json,
// server https://api.meshy.ai/openapi). v1 is not read any more: every v1
// endpoint that has a v2 version stops working on 2027-03-15 ("API v1 gets no
// new features after January 15, 2027", docs.meshy.ai/api/deprecations), and
// the adapter posts to v2 since 2026-12-23.
//
// Carried, mapping mirrors litegen-core/src/providers/model3d/meshy.rs:
//  - the operations rigging (POST /v2/rigging) and animation
//    (POST /v2/animations). Their bodies have no model field, so the vendor id
//    is the endpoint's path;
//  - the geometry models of text-to-3d, image-to-3d and multi-image-to-3d
//    (`GENERATORS`): the vendor id is the `ai_model` value. The `latest`
//    aliases name one of these models, so they are not ids of their own;
//  - the texture models of retexture (`TEXTURERS`): the vendor id is the
//    `texture_model` value behind `retexture:`, since `meshy-6-lite` names a
//    geometry model too.
// "New" is scoped to those models and to the POST paths litegen has an
// operation for (rig, animate, text-to-motion, remesh). The animation library
// (the action ids meshy/animate offers) is snapshotted as `id key` lines so an
// added or removed clip shows as a changed snapshot. The price and
// deprecation pages are markdown twins; only their tables are kept.
import { openapiExcerpt } from '../extract.mjs';

const MODELS = {
  'meshy/rig': '/v2/rigging',
  'meshy/animate': '/v2/animations',
  'meshy/remesh': '/v2/remesh',
  'meshy/meshy-7.5': 'meshy-7.5',
  'meshy/meshy-7.1': 'meshy-7.1',
  'meshy/meshy-t3-preview': 'meshy-t3-preview',
  'meshy/meshy-t2.5': 'meshy-t2.5',
  'meshy/meshy-t2': 'meshy-t2',
  'meshy/meshy-6-lite': 'meshy-6-lite',
  'meshy/meshy-7-retexture': 'retexture:meshy-7',
  'meshy/meshy-n1-retexture': 'retexture:meshy-n1',
  'meshy/meshy-6-lite-retexture': 'retexture:meshy-6-lite',
};
const GENERATION = ['/v2/text-to-3d', '/v2/image-to-3d', '/v2/multi-image-to-3d'];
const OPERATIONS = /^\/v2\/(?:rigging|animations|text-to-motion|video-to-motion|remesh)$/;
const PATHS = [...GENERATION, '/v2/retexture', '/v2/rigging', '/v2/animations', '/v2/remesh'];

/** The values of one field of an endpoint's JSON body. */
function bodyEnum(spec, path, field) {
  const deref = (s) => (s?.$ref ? s.$ref.split('/').slice(1).reduce((o, k) => o?.[k], spec) : s);
  const body = deref(deref(spec.paths?.[path]?.post?.requestBody)?.content?.['application/json']?.schema);
  const values = deref(body?.properties?.[field])?.enum;
  if (!Array.isArray(values)) throw new Error(`POST ${path} lists no ${field} values`);
  return values.filter((v) => typeof v === 'string');
}

/** The table rows of a markdown page whose first cells match `pattern`, links dropped. */
function tableRows(md, pattern) {
  const rows = md.split('\n').filter((l) => pattern.test(l)).map((l) => l.replace(/\[([^\]]+)\]\([^)]*\)/g, '$1').trim());
  if (!rows.length) throw new Error(`page has no table row like ${pattern}`);
  return rows;
}

/** The texture models of retexture, each as this definition's vendor id. */
const retextureIds = (spec) => bodyEnum(spec, '/v2/retexture', 'texture_model').map((id) => `retexture:${id}`);

export default {
  provider: 'meshy',
  models: MODELS,
  sources: [
    {
      key: 'openapi',
      url: 'https://docs.meshy.ai/api/v2/openapi.json',
      expect: 'json',
      extract: (spec) => [
        ...Object.keys(spec.paths ?? {}).filter((p) => OPERATIONS.test(p) && spec.paths[p].post),
        ...GENERATION.flatMap((p) => bodyEnum(spec, p, 'ai_model')).filter((id) => !/latest$/.test(id)),
        ...retextureIds(spec),
      ],
      snapshot: (spec, _body, { ours }) => openapiExcerpt(spec, { paths: PATHS, ours }) + retextureIds(spec).sort().join('\n') + '\n',
    },
    {
      key: 'library',
      url: 'https://api.meshy.ai/web/public/animations/resources',
      expect: 'json',
      index: true,
      extract: (lib) => {
        const list = (lib.result ?? lib).list;
        if (!Array.isArray(list)) throw new Error('library has no `list`');
        return list.filter((a) => a.id >= 0).map((a) => String(a.id));
      },
      snapshot: (lib) => (lib.result ?? lib).list
        .filter((a) => a.id >= 0)
        .sort((a, b) => a.id - b.id)
        .map((a) => `${a.id} ${a.key}`)
        .join('\n') + '\n',
    },
    {
      // Credits per task, per model and texture size ("| | Mesh with 8K textures | 35 | …").
      key: 'pricing',
      prices: true,
      url: 'https://docs.meshy.ai/api/pricing.md',
      expect: 'text',
      index: true,
      extract: (md) => tableRows(md, /^\| \[(?:Text to 3D|Image to 3D|Multi-Image to 3D|Retexture|Rigging|Animation|Remesh)\]/).map((l) => l.split(' | ')[0].slice(2)),
      snapshot: (md) => tableRows(md, /^\| (?:API \| (?:Configuration|Texture resolution)|\[(?:Text to 3D|Image to 3D|Multi-Image to 3D|Retexture|Rigging|Animation|Remesh)\]|Ultra geometry|Low-poly|\| (?:Mesh|8K|Up to))/).join('\n') + '\n',
    },
    {
      // Which models are active, deprecated or retired, and when they stop.
      key: 'deprecations',
      url: 'https://docs.meshy.ai/api/deprecations.md',
      expect: 'text',
      index: true,
      extract: (md) => tableRows(md, /^\| `(?:meshy|model_type)[^`]*` \|/).map((l) => l.match(/`([^`]+)`/)[1]),
      snapshot: (md) => [...tableRows(md, /^\| `(?:meshy|model_type)[^`]*` \|/), ...tableRows(md, /^\| 20\d\d-\d\d-\d\d \|/)].join('\n') + '\n',
    },
  ],
  acknowledged: [
    { id: 'meshy-6', reason: 'skipped 2026-12-23: deprecated 2026-12-16, retires 2027-01-28 ("From January 28, 2027, requests that send `meshy-6` return `400`"); its replacement meshy-7.5 is carried' },
  ],
  untyped: {},
};
