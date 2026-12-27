// Ideogram — the OpenAPI specs behind the developer docs (developer.ideogram.ai,
// a Fern site since 2026-10). The docs are versioned: v2 (the default) is a new
// API, `POST /v2/{content}/{action}/{model}`; v1 is the API our 3.0 and 4.0 rows
// call, and "keeps working" (ideogram-api/api-overview.md, "Moving from v1"; on
// 2026-12-23 deprecations.md still says "No endpoint has a removal date.").
//
// Where the specs live (moved 2026-10, re-read 2026-10-30): /.well-known/api-catalog
// maps each version's reference to its spec — v1 → /openapi/ideogram-api-v1.yaml,
// v2 → /openapi/ideogram-api-v2.yaml — each with a .json twin, which is what we
// read (/openapi.json, the "Available APIs" picker, links the same two .json
// files). The old Fern names (/openapi/api-reference-2.json for v1,
// /openapi/api-reference.json for v2) now 404. If the files move again, each
// source fails loudly (the v1 extract finds no /v1/ path, the v2 extract no
// /v2/ path), and the api-catalog says where they went.
// api.ideogram.ai/openapi.json now redirects to the v2 docs spec.
//
// No model id is sent: every id maps to the endpoint that serves it. On v1 the
// adapter POSTs the three 3.0 litegen ids to /v1/ideogram-v3/generate and the
// three 4.0 ids to /v1/ideogram-v4/generate, varying only `rendering_speed`
// (omitted / TURBO / QUALITY), so each maps to the generation slug in its v1
// path (what the adapter sends). That generation's v2 twin is acknowledged, not
// mapped: the adapter never sends it, so its going away is no desync.
//
// The ids a source lists:
// - v1: the model slugs of /v1/{model}/generate (Ideogram 3.0, 4.0) and
//   /v1/text-to-image/{model} (P-Image), sync and async, transparent folded
//   into its generation;
// - v2: every operation, since each is one model doing one thing: its path
//   after /v2/, without the `image/generate/` most have (`ideogram-4-6`,
//   `remix/ideogram-4-6`, `video/kling-4`, `svg/generate/ideogram-vector-1`,
//   `3d/tripo-3-1`, `tool/ad-resizer`), so a new model, a new action on an old
//   one and a new kind of output all surface. Until 2026-12 this read only the
//   generate, precise-edit and video paths, which is how the remix, vector, 3D
//   and background endpoints went unreported; and each video model had an
//   endpoint a mode (`{model}-{text,image,reference}-to-video`), now one.
// The v1 spec's `V_n` enums are not used: ModelEnum only serves the legacy
// pre-3.0 /generate family, and its `V_4` is DescribeModelVersion (the
// /describe captioner), not a generation endpoint.
//
// Typings: the request schemas of the endpoints the adapters call. Mapping
// mirrors litegen-core/src/providers/image/ideogram.rs `generation` and
// video/ideogram.rs `MODELS`.
import { openapiExcerpt } from '../extract.mjs';

const ENDPOINTS = ['/v1/ideogram-v3/generate', '/v1/ideogram-v4/generate'];

const V1_GENERATE = [
  /^\/v1\/(?!async\/)([^/]+)\/(?:async\/)?generate(?:-transparent)?$/, // /v1/ideogram-v4/generate, …/async/generate-transparent
  /^\/v1\/(?:async\/)?text-to-image\/([^/]+)$/, // /v1/text-to-image/p-image-ideogram, /v1/async/text-to-image/…
];

const postPaths = (spec) =>
  Object.entries(spec.paths)
    .filter(([, ops]) => ops.post)
    .map(([path]) => path);

const v1GenerationModels = (spec) =>
  postPaths(spec).flatMap((path) => V1_GENERATE.map((re) => path.match(re)?.[1]).filter(Boolean));

// The v2 endpoint of each litegen id the adapters serve there, as its id here.
const V2_MODELS = {
  'ideogram/ideogram-4-5': 'ideogram-4-5',
  'ideogram/ideogram-4-5-precise-edit': 'precise-edit/ideogram-4-5',
  'ideogram/ideogram-4-5-remix': 'remix/ideogram-4-5',
  'ideogram/ideogram-4-6': 'ideogram-4-6',
  'ideogram/ideogram-4-6-precise-edit': 'precise-edit/ideogram-4-6',
  'ideogram/ideogram-4-6-remix': 'remix/ideogram-4-6',
  'ideogram/ideogram-4-transparent': 'ideogram-4-transparent',
  'ideogram/ideogram-3-transparent': 'ideogram-3-transparent',
  'ideogram/ideogram-vector-1': 'svg/generate/ideogram-vector-1',
  'ideogram/ideogram-vector-1-vectorize': 'svg/vectorize/ideogram-vector-1',
  'ideogram/remove-background': 'remove-background/ideogram-1',
  'ideogram/ideogram-3-replace-background': 'replace-background/ideogram-3',
  // Resold on v2, carried as Ideogram routes (2026-11-04; video 2026-11-10).
  'ideogram/nano-banana-2': 'nano-banana-2',
  'ideogram/nano-banana-2-1': 'nano-banana-2-1',
  'ideogram/nano-banana-pro': 'nano-banana-pro',
  'ideogram/nano-banana-3': 'nano-banana-3',
  'ideogram/seedream-5-5': 'seedream-5-5',
  'ideogram/p-image-ideogram': 'p-image-ideogram',
  'ideogram/kling-3-standard': 'video/kling-3-standard',
  'ideogram/kling-4': 'video/kling-4',
  'ideogram/minimax-h3': 'video/minimax-h3',
  'ideogram/seedance-2': 'video/seedance-2',
  'ideogram/seedance-2-5': 'video/seedance-2-5',
};

const v2Id = (path) =>
  path
    .replace(/^\/v2\//, '')
    .replace(/^image\/(?:generate\/)?/, '')
    .replace(/^(video|3d)\/generate\//, '$1/');

const v2Operations = (spec) => postPaths(spec).filter((path) => path.startsWith('/v2/'));

// Each carried endpoint's schema, then each carried id beside its endpoint.
const v2Typings = (spec, ours) => {
  const carried = v2Operations(spec).filter((path) => Object.values(V2_MODELS).includes(v2Id(path)));
  return openapiExcerpt(spec, { paths: carried, ours }) + carried.map((path) => `${v2Id(path)}: ${path}`).sort().join('\n') + '\n';
};

// The price catalog's rates for what we carry, so a price change shows as a
// changed snapshot: the priced offerings of its image, vector, video and 3D
// sections (US$ micros), and the `entries` that alone price three resold models.
const PRICED_SECTIONS = ['image_generation', 'vector_generation', 'video', 'three_d'];
const PRICED_ENTRIES = ['nano_banana_2_1_generation', 'nano_banana_3_generation', 'seedream_5_5_generation'];
const prices = (catalog) => {
  const lines = [];
  for (const id of PRICED_SECTIONS) {
    const section = catalog.public_pricing?.sections?.find((s) => s.id === id);
    if (!section) throw new Error(`no "${id}" section in the usage-pricing catalog`);
    for (const g of section.groups) {
      for (const o of g.offerings) {
        lines.push(`## ${o.id} (${o.endpoint?.path ?? 'no endpoint'})`);
        if (o.price) lines.push(`${o.price.amount}`);
        for (const r of o.usage_rates?.rows ?? []) {
          lines.push(`${r.label}: ${Object.entries(r.values).map(([k, v]) => `${k}=${v.amount}`).join(' ')}`);
        }
      }
    }
  }
  for (const id of PRICED_ENTRIES) {
    const entries = (catalog.entries ?? []).filter((e) => e.billing_identifier === id);
    if (!entries.length) throw new Error(`no "${id}" entries in the usage-pricing catalog`);
    lines.push(`## entries: ${id}`);
    lines.push(...entries.map((e) => `${Object.entries(e.dimensions).map(([k, v]) => `${k}=${v}`).join(' ')}: ${e.price.amount} ${e.price.currency}`).sort());
  }
  return lines.join('\n') + '\n';
};

const noPrice = 'no price published (read 2026-12-23): Ideogram\'s price catalog has only a usage-billed entry for it, no rate a quote could use';
const ownModel = 'runs a model the customer trained at Ideogram (custom_model_uri), not one litegen can list';
const legacy = 'legacy Ideogram 2.x, which 3.0, 4.0, 4.5 and 4.6 replace';
const tokens = "no price litegen can quote (read 2026-11-04 from https://ideogram.ai/api/usage-pricing/catalog, re-read 2026-12-23): Ideogram bills OpenAI's tokens as used";
const automatic = 'automatic model selection: it runs a model Ideogram picks, priced by that model; litegen carries each model by id';
const outputSize = "priced by the output's size, which follows the source image's: the quote can't see it (read 2026-12-23)";
const threeD = 'a 3D model Ideogram resells (its /v2/3d family, read 2026-12-23): litegen has no Ideogram 3D adapter yet; reported for a decision';
const acknowledge = (reason, ids) => ids.map((id) => ({ id, reason }));

export default {
  provider: 'ideogram',
  models: {
    'ideogram/ideogram-v3': 'ideogram-v3',
    'ideogram/ideogram-v3-turbo': 'ideogram-v3',
    'ideogram/ideogram-v3-quality': 'ideogram-v3',
    'ideogram/ideogram-v4': 'ideogram-v4',
    'ideogram/ideogram-v4-turbo': 'ideogram-v4',
    'ideogram/ideogram-v4-quality': 'ideogram-v4',
    ...V2_MODELS,
  },
  sources: [
    {
      // v1 API reference (the 3.0 and 4.0 rows' endpoints).
      key: 'openapi',
      url: 'https://developer.ideogram.ai/openapi/ideogram-api-v1.json',
      expect: 'json',
      extract: v1GenerationModels,
      snapshot: (spec, _body, { ours }) => openapiExcerpt(spec, { paths: ENDPOINTS, ours }),
    },
    {
      // v2 API reference: where every new model ships.
      key: 'openapi-v2',
      url: 'https://developer.ideogram.ai/openapi/ideogram-api-v2.json',
      expect: 'json',
      extract: (spec) => v2Operations(spec).map(v2Id),
      snapshot: (spec, _body, { ours }) => v2Typings(spec, ours),
    },
    {
      // The price catalog behind ideogram.ai's pricing page (JSON).
      key: 'prices',
      prices: true,
      index: true,
      url: 'https://ideogram.ai/api/usage-pricing/catalog',
      expect: 'json',
      extract: (catalog) => (catalog.public_pricing?.sections ?? []).flatMap((s) => s.groups.flatMap((g) => g.offerings.map((o) => o.id))),
      snapshot: prices,
    },
  ],
  acknowledged: [
    ...acknowledge('v2 twin of a carried v1 generation (ideogram-v3 / ideogram-v4); the adapter calls v1, whose slug is the mapping', ['ideogram-3', 'ideogram-4']),
    ...acknowledge("v2 twin of v1's character reference, which the ideogram-v3 rows take as their `character` role", ['ideogram-3-character']),
    ...acknowledge(automatic, ['auto', 'precise-edit/auto', 'remix/auto', 'reframe/auto', 'upscale/auto', 'video/auto', 'video/upscale/auto', '3d/auto']),
    // Models Ideogram's v2 resells are carried as Ideogram routes (the user,
    // 2026-11-04: "like how litellm can still use openrouter"); these lack a
    // price litegen can bill.
    ...acknowledge(tokens, [
      'gpt-image-2', 'gpt-image-2-5-flare', 'gpt-image-2-5-sunburst', 'gpt-image-2-6-flare', 'gpt-image-2-6-sunburst',
      'svg/generate/gpt-image-2-6-flare', 'svg/generate/gpt-image-2-6-sunburst', 'replace-background/gpt-image-2',
    ]),
    ...acknowledge(noPrice, [
      'z-image', 'replace-background/ideogram-4-5', 'upscale/nano-banana-pro', 'reframe/nano-banana-2',
      'video/kling-4-5-preview', 'video/seedance-2-6', 'video/seedance-2-5-flash', 'video/muse-video-2', 'video/gemini-omni-flash-1-2', 'video/happy-wan', 'video/p-video-2-pro',
    ]),
    ...acknowledge(legacy, ['ideogram-2', 'ideogram-2a', 'remix/ideogram-2', 'remix/ideogram-2a']),
    ...acknowledge(ownModel, ['ideogram-3-custom-model', 'ideogram-4-custom-model', 'remix/ideogram-3-custom-model', 'inpaint/ideogram-3-custom-model']),
    ...acknowledge('skipped 2026-12-23: remix on an older model; 4.6 and 4.5 remix are carried', ['remix/ideogram-4', 'remix/ideogram-3', 'remix/ideogram-3-character']),
    ...acknowledge("skipped 2026-12-23: Ideogram 3.0's mask edit and reframe (v1's too, never carried); 4.5 and 4.6 and their Precise Edit take masks", ['inpaint/ideogram-3', 'inpaint/ideogram-3-character', 'reframe/ideogram-3']),
    ...acknowledge(outputSize, [
      'upscale/topaz-bloom-2', 'upscale/topaz-redefine', 'upscale/topaz-standard-2', 'upscale/topaz-text-refine', 'upscale/topaz-wonder-3-5', 'upscale/topaz-wonder-4',
      'remove-object/ideogram-1',
    ]),
    ...acknowledge('skipped 2026-12-23: upscales a video already stored at Ideogram, named by its asset id', ['video/upscale/topaz-starlight-2-7']),
    ...acknowledge(threeD, ['3d/hunyuan-3d-3-1-pro', '3d/hunyuan-3d-3-1-rapid', '3d/meshy-7-5', '3d/seed3d-3', '3d/tripo-3-1']),
    ...acknowledge('not image generation (read 2026-12-23): it reads an image (masks, a caption, layers) and makes none', [
      'segment/sam-3', 'describe/ideogram-3', 'describe/ideogram-4', 'design/layerize/ideogram-3', 'design/layerize/ideogram-4-6',
    ]),
    ...acknowledge('one image in and a set of layers out, and an answer has no place for a layer\'s name and order (read 2026-12-27)', [
      'design/layerize/auto', 'design/layerize/nano-banana-3', 'design/layerize/seedream-5-0-flash', 'design/layerize/seedream-5-0-pro', 'design/layerize/seedream-5-5',
      'design/layerize-text/ideogram-layerize-1',
    ]),
    ...acknowledge('a finished workflow for ads and product photos, not a model (read 2026-12-23)', ['tool/ad-resizer', 'tool/colorways', 'tool/ghost-mannequin', 'tool/material-swap']),
  ],
};
