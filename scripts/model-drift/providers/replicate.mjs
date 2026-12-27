// Replicate — an aggregator whose API needs a token, so the sources are its
// public, server-rendered model pages. "New" is scoped to the owners and
// families we carry:
//  - black-forest-labs flux*: the owner page lists every model the owner
//    publishes (no pagination).
//  - stability-ai sd* (stable-diffusion*, sdxl): the owner page, minus its
//    language and audio models. Its SD 3.5 models ran on Stability's own API and
//    went with it (all three pages answered 404 on 2026-12-23).
//  - video: replicate/video is a community AnimateDiff build
//    (lucataco/animate-diff) pinned to one version, so its versions page is its
//    source. Replicate's text-to-video collection is a curated showcase, not a
//    listing, and the vendor families in it (Kling, Veo, Hailuo, …) are checked
//    through our direct providers for those vendors.
// Models the adapter calls at a pinned version are mapped to Replicate's
// `owner/name:version` reference, read from the model's versions page, so a
// pinned version that disappears upstream reports that model as missing. Those
// snapshots list the model's versions (a new version shows as "changed") plus
// the pinned version's input schema.
// Official models the adapter calls versionless (POST
// /v1/models/{owner}/{name}/predictions) get their typings from the model's
// public API schema page (/{owner}/{name}/api/schema, no token), which embeds
// the input schema of the version that endpoint serves. Those snapshots hold
// that input schema, whether the versionless endpoint still serves the model
// (the adapter's only call path for it), and Replicate's per-unit price. The
// served version id is left out: official models re-deploy often, and only a
// schema change matters to the catalog.
// Mapping mirrors litegen-core/src/providers/image/replicate.rs
// `resolve_model_version` and video/replicate.rs `resolve_model_version`
// (replicate/video is its AnimateDiff fallback arm).
import { openapiExcerpt } from '../extract.mjs';

const SDXL = { slug: 'stability-ai/sdxl', version: '39ed52f2a78e934b3ba6e2a89f5b1c712de7dfea535525255b1aa35c5565e08b' };
const ANIMATE_DIFF = { slug: 'lucataco/animate-diff', version: 'beecf59c4aee8d81bf04f0381033dfa10dc16e845b4ae00d281e2fa377e48a9f' };
const PINNED = [SDXL, ANIMATE_DIFF];

const ref = ({ slug, version }) => `${slug}:${version}`;

const MODELS = {
  'replicate/flux-pro': 'black-forest-labs/flux-pro',
  'replicate/flux-1.1-pro': 'black-forest-labs/flux-1.1-pro',
  'replicate/flux-dev': 'black-forest-labs/flux-dev',
  'replicate/flux-schnell': 'black-forest-labs/flux-schnell',
  'replicate/flux-3-image': 'black-forest-labs/flux-3-image',
  'replicate/flux-3.1-image': 'black-forest-labs/flux-3.1-image',
  // Carried beside BFL's own and fal's routes: a hub's route is carried whether
  // or not the vendor is carried direct (the user, 2026-11-04).
  'replicate/flux-2-pro': 'black-forest-labs/flux-2-pro',
  'replicate/flux-2-max': 'black-forest-labs/flux-2-max',
  'replicate/flux-2-flex': 'black-forest-labs/flux-2-flex',
  'replicate/flux-2-dev': 'black-forest-labs/flux-2-dev',
  'replicate/flux-2-klein-9b': 'black-forest-labs/flux-2-klein-9b',
  'replicate/flux-2-klein-4b': 'black-forest-labs/flux-2-klein-4b',
  'replicate/flux-kontext-pro': 'black-forest-labs/flux-kontext-pro',
  'replicate/flux-kontext-max': 'black-forest-labs/flux-kontext-max',
  'replicate/flux-1.1-pro-ultra': 'black-forest-labs/flux-1.1-pro-ultra',
  'replicate/flux-fill-pro': 'black-forest-labs/flux-fill-pro',
  'replicate/sdxl': ref(SDXL),
  'replicate/sd3': 'stability-ai/stable-diffusion-3',
  'replicate/video': ref(ANIMATE_DIFF),
  'replicate/flux-3-video': 'black-forest-labs/flux-3',
};

// Official models: the ones the adapter addresses by owner/name, no version.
const OFFICIAL = Object.values(MODELS).filter((id) => !id.includes(':'));

// `owner/name:version` for every version the page links to.
const versionRefs = (body, slug) =>
  [...body.matchAll(/href="\/([\w.-]+\/[\w.-]+)\/versions\/([0-9a-f]{64})"/g)].filter((m) => m[1] === slug).map((m) => `${m[1]}:${m[2]}`);

// Replicate's server-rendered pages pass their data to React as JSON blocks.
function* reactProps(body) {
  for (const m of body.matchAll(/<script id="react-component-props-[^"]*" type="application\/json">([\s\S]*?)<\/script>/g)) {
    try {
      yield JSON.parse(m[1]);
    } catch {
      continue;
    }
  }
}

const predictionsExcerpt = (doc) => openapiExcerpt(doc, { paths: ['/predictions'], ours: [] });

// The versions page embeds each version's Cog OpenAPI schema in React props.
function pinnedSchema(body, { slug, version }) {
  for (const props of reactProps(body)) {
    const doc = props?.version?.id === version ? props.version._extras?.dereferenced_openapi_schema : undefined;
    if (doc) return predictionsExcerpt(doc);
  }
  return `pinned version ${slug}:${version} is not on this page\n`;
}

// The API schema page's props: the model, whether it is served versionless,
// and the served version's Cog OpenAPI schema. Undefined if the page stopped
// embedding them, so the source fails instead of snapshotting nothing.
function apiSchemaProps(body, slug) {
  for (const props of reactProps(body)) {
    const doc = props?.version?._extras?.dereferenced_openapi_schema;
    const owner = props?.model?.owner;
    if (props?.operations && doc && owner && `${owner}/${props.model.name}` === slug) return { props, doc };
  }
  return undefined;
}

// "$0.04 per output image [image_output_count]", one line per price tier.
function priceLines(body) {
  for (const props of reactProps(body)) {
    if (!('billingConfig' in (props ?? {}))) continue;
    const tiers = props.billingConfig?.current_tiers ?? [];
    if (tiers.length === 0) return '(no per-unit price: billed by hardware time)';
    return tiers
      .flatMap((t) => {
        const when = (t.criteria ?? []).map((c) => `${c.title} ${c.type} ${c.value}`).join(', ');
        return (t.prices ?? []).map((p) => `${p.price} ${p.title} [${p.metric}]${when ? ` when ${when}` : ''}`);
      })
      .join('\n');
  }
  return '(no price on this page)';
}

const schemaPage = (slug) => ({
  prices: Object.keys(MODELS).filter((id) => MODELS[id] === slug),
  key: `${slug.split('/')[1].replace(/\./g, '-')}-schema`,
  url: `https://replicate.com/${slug}/api/schema`,
  expect: 'html',
  // The model the page documents, only when it embeds that model's schema.
  extract: (_html, body) => (apiSchemaProps(body, slug) ? [slug] : []),
  snapshot: (_html, body) => {
    const { props, doc } = apiSchemaProps(body, slug);
    return (
      `# ${slug}\n` +
      `served by POST /v1/models/${slug}/predictions (versionless): ${props.usesVersionlessApi === true}\n` +
      `disabled for predictions: ${props.version._extras.disabled_for_predictions === true}\n\n` +
      `# price\n${priceLines(body)}\n\n` +
      `# input schema of the served version\n${predictionsExcerpt(doc)}`
    );
  },
});

const versionsPage = (key, pin) => ({
  key,
  url: `https://replicate.com/${pin.slug}/versions`,
  expect: 'html',
  extract: (_html, body) => versionRefs(body, pin.slug),
  snapshot: (_html, body) =>
    `# versions\n${[...new Set(versionRefs(body, pin.slug))].sort().join('\n')}\n\n` +
    `# input schema of the pinned version ${pin.version.slice(0, 8)}\n${pinnedSchema(body, pin)}`,
});

export default {
  provider: 'replicate',
  models: MODELS,
  unpublishedPrices: {
    'replicate/sdxl': 'billed by GPU time: the row covers the estimate its page draws by script',
  },
  sources: [
    {
      key: 'black-forest-labs',
      url: 'https://replicate.com/black-forest-labs',
      expect: 'html',
      extract: /href="\/(black-forest-labs\/flux[\w.-]*)"/g,
    },
    {
      key: 'stability-ai',
      url: 'https://replicate.com/stability-ai',
      expect: 'html',
      extract: /href="\/(stability-ai\/(?:stable-diffusion|sdxl|sd\d)[\w.-]*)"/g,
    },
    versionsPage('sdxl-versions', SDXL),
    versionsPage('animate-diff-versions', ANIMATE_DIFF),
    ...OFFICIAL.map(schemaPage),
  ],
  acknowledged: [
    { id: SDXL.slug, reason: `carried at a pinned version — matched as ${SDXL.slug}:<version> through its versions page` },
    {
      pattern: new RegExp(`^(?:${PINNED.map((p) => p.slug.replace(/[.]/g, '\\.')).join('|')}):[0-9a-f]{64}$`),
      reason: 'another version of a model we pin to one version — a new version shows as a changed *-versions snapshot, not as a new model',
    },
    // Listed one by one, so a new FLUX model still surfaces.
    ...['flux-canny-dev', 'flux-canny-pro', 'flux-depth-dev', 'flux-depth-pro'].map((name) => ({
      id: `black-forest-labs/${name}`,
      reason: 'skipped 2026-12-23: it follows a control image (edges, depth), which no litegen reference role names',
    })),
    ...[
      'flux-dev-lora',
      'flux-schnell-lora',
      'flux-kontext-dev-lora',
      'flux-2-klein-4b-base-lora',
      'flux-2-klein-9b-base-lora',
      'flux-pro-finetuned',
      'flux-1.1-pro-ultra-finetuned',
    ].map((name) => ({
      id: `black-forest-labs/${name}`,
      reason: "skipped 2026-12-23: it runs the caller's own LoRA or finetune, which a catalog row can't name",
    })),
    ...['flux-fill-dev', 'flux-kontext-dev', 'flux-krea-dev', 'flux-redux-dev', 'flux-redux-schnell', 'flux-2-klein-4b-base', 'flux-2-klein-9b-base'].map((name) => ({
      id: `black-forest-labs/${name}`,
      reason: 'brought to the user 2026-12-23: an open-weights variant (a FLUX.1 tool, or an undistilled [klein]) of a model carried here',
    })),
    ...['flux-video-upscale', 'flux-video-upscale-v2'].map((name) => ({
      id: `black-forest-labs/${name}`,
      reason: 'brought to the user 2026-12-23: it upscales a clip, billed by that clip; litegen has no video upscale operation',
    })),
    ...['stable-diffusion', 'stable-diffusion-img2img', 'stable-diffusion-inpainting'].map((name) => ({
      id: `stability-ai/${name}`,
      reason: 'skipped 2026-09-11: an SD 1.5/2.1-era model',
    })),
  ],
};
