// Black Forest Labs — two sources:
//  - openapi: the OpenAPI spec the API itself serves (FastAPI). Every model is
//    its own endpoint, `POST /v1/{model}`, so the vendor id is the path after
//    /v1/ (the body has no `model` field). The docs (docs.bfl.ml, llms.txt)
//    render their API reference from this same spec, so they add no second
//    signal.
//  - pricing: index: the docs' price table. Its .md twin has the table with its
//    price cells empty: a component draws them from a `const rates={…}` object
//    in the page's own code, which the snapshot lists, one line a rate, in
//    credits ("1 credit = $0.01 USD"). List prices: a discount shows only on
//    bfl.ai/pricing. FLUX 3.1 Image's rates are only there too (the docs' table
//    links to it).
// Mapping mirrors litegen-core/src/providers/image/bfl.rs `resolve_model`
// (strip `bfl/`; the adapter POSTs to https://api.bfl.ai/v1/{id}) and
// video/bfl.rs `Endpoint::of`.
import { openapiExcerpt } from '../extract.mjs';

const MODELS = {
  'bfl/flux-pro-1.1': 'flux-pro-1.1',
  'bfl/flux-dev': 'flux-dev',
  'bfl/flux-pro-1.1-ultra': 'flux-pro-1.1-ultra',
  'bfl/flux-kontext-pro': 'flux-kontext-pro',
  'bfl/flux-kontext-max': 'flux-kontext-max',
  'bfl/flux-pro-1.0-fill': 'flux-pro-1.0-fill',
  'bfl/flux-2-pro': 'flux-2-pro',
  'bfl/flux-2-max': 'flux-2-max',
  'bfl/flux-2-klein-9b': 'flux-2-klein-9b',
  'bfl/flux-2-klein-4b': 'flux-2-klein-4b',
  'bfl/flux-2-flex': 'flux-2-flex',
  'bfl/flux-3-image': 'flux-3-image',
  'bfl/flux-3-image-klein': 'flux-3-image-klein',
  'bfl/flux-3.1-image': 'flux-3.1-image',
  'bfl/flux-3.1-video': 'flux-3.1-video',
  'bfl/flux-3-video': 'flux-3-video',
  // The same endpoint, in its `v2v` mode.
  'bfl/flux-3-extend-video': 'flux-3-video',
  'bfl/flux-3-edit-video': 'flux-tools/video-edit-v1',
};

// The endpoints the adapters call.
const ENDPOINTS = [...new Set(Object.values(MODELS))].map((id) => `/v1/${id}`);

// Model endpoints: POSTs under /v1/ that the spec tags "Models", or that are
// named flux-* so a retag cannot silently drop one. This includes the FLUX
// Tools (/v1/flux-tools/erase-v1, …): they are model endpoints BFL sells, and
// the id is exactly the path segment the adapter would send. Utility POSTs
// (/v1/delete_finetune) are neither.
const modelEndpoints = (spec) =>
  Object.entries(spec.paths)
    .filter(([path, ops]) => path.startsWith('/v1/') && ops.post && ((ops.post.tags ?? []).includes('Models') || path.startsWith('/v1/flux-')))
    .map(([path]) => path.slice('/v1/'.length));

/** The price table's rates, endpoint → rate name → credits, from the page's own code. */
function rates(html) {
  const at = html.indexOf('const rates={');
  if (at < 0) throw new Error('the pricing page has no `const rates={…}` table in its code — restructured');
  const open = html.indexOf('{', at);
  let depth = 0;
  let end = open;
  for (; end < html.length; end++) {
    if (html[end] === '{') depth += 1;
    else if (html[end] === '}' && --depth === 0) break;
  }
  // The object sits in a string in the page's JSON payload, so its quotes are
  // escaped; its keys are bare words and its numbers may start with a point.
  const js = html.slice(open, end + 1).replaceAll('\\', '');
  try {
    return JSON.parse(js.replace(/([{,])([A-Za-z_]\w*):/g, '$1"$2":').replace(/:\./g, ':0.'));
  } catch (e) {
    throw new Error(`the pricing page's rates are no longer a plain table: ${e.message}`);
  }
}

const rateLines = (node, path = []) =>
  Object.entries(node).flatMap(([key, value]) => (value && typeof value === 'object' ? rateLines(value, [...path, key]) : [`${[...path, key].join(' ')} ${value}`]));

export default {
  provider: 'bfl',
  models: MODELS,
  unpublishedPrices: {
    'bfl/flux-dev': 'on neither price page any more (2026-12-23): the row keeps the last price BFL published',
  },
  sources: [
    {
      key: 'openapi',
      url: 'https://api.bfl.ai/openapi.json',
      expect: 'json',
      extract: modelEndpoints,
      snapshot: (spec, _body, { ours }) => openapiExcerpt(spec, { paths: ENDPOINTS, ours }),
    },
    {
      key: 'pricing',
      // bfl.ai/pricing alone prices FLUX 3.1 Image: its row quotes that page.
      prices: Object.keys(MODELS).filter((id) => !['bfl/flux-dev', 'bfl/flux-3.1-image'].includes(id)),
      index: true,
      url: 'https://docs.bfl.ml/quick_start/pricing',
      expect: 'html',
      extract: (_html, body) => Object.keys(rates(body)),
      snapshot: (_html, body) => rateLines(rates(body)).join('\n') + '\n',
    },
  ],
  // Preview channels are listed by id, not by a -preview pattern, so a model
  // that launches preview-only still surfaces as new. The tools are listed one
  // by one for the same reason.
  acknowledged: [
    ...['flux-2-pro-preview', 'flux-2-klein-9b-preview'].map((id) => ({
      id,
      reason: `preview channel of ${id.replace(/-preview$/, '')} — docs: "where our latest … improvements land first. For stable production use, prefer" the un-suffixed endpoint`,
    })),
    {
      id: 'flux-pro-1.1-ultra-finetuned',
      reason: 'FLUX.1 Finetuning API deprecated 2025-10-31 (docs.bfl.ml/release-notes: "No migration path available"); the spec still lists it',
    },
    {
      id: 'flux-pro-1.0-expand',
      reason: 'skipped 2026-12-23: BFL publishes no price for it (bfl.ai/pricing and the docs price FLUX.1 Fill alone)',
    },
    ...['outpainting-v1', 'erase-v1', 'deblur-v1', 'vto-v1', 'vto-v2'].map((id) => ({
      id: `flux-tools/${id}`,
      reason: 'brought to the user 2026-12-23: an edit tool billed by the megapixels of the image it is given, which a quote does not know',
    })),
    ...['video-upscale-v1', 'video-upscale-v2'].map((id) => ({
      id: `flux-tools/${id}`,
      reason: 'enlarges a clip, which litegen has no task for (2026-12-23)',
    })),
  ],
};
