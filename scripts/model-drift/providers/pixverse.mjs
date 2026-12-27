// PixVerse — apidog docs: every API page has a `.md` twin that embeds the
// endpoint's OpenAPI spec as a ```yaml block, and llms.txt indexes the pages.
// The adapter (litegen-core/src/providers/video/pixverse.rs) calls five
// generate endpoints — text/, img/ (first frame), transition/ (first + last
// frame), fusion/ (reference images) and multi_transition/ (timed keyframes) —
// and uploads their images to image/upload first.
// text/ and img/ give `model` no enum: its description is where the accepted
// values are listed ("Video generation model: v7, v6-max, …"), so ids are read
// from that one property of each generate endpoint, never from the page at
// large (where "v2" is the API version). The per-model rules live in
// descriptions too ("V5.5/V5.6: 5, 8, or 10 (10 seconds unavailable at
// 1080p)"), so each snapshot keeps the request properties' descriptions beside
// the pruned schema. The YAML is read by extract.mjs's strict block-YAML reader
// (the drift core has no YAML dependency). The pricing page is the `pricing`
// snapshot: what a credit costs, and the credits each model carried charges.
// Mapping mirrors litegen-core/src/providers/video/pixverse.rs (strip `pixverse/`).
import { markdownExcerpt, openapiExcerpt, parseYaml, plainText } from '../extract.mjs';

const DOCS = 'https://docs.platform.pixverse.ai';
const UPLOAD = '/openapi/v2/image/upload';
// Model-version tokens: v3.5, v6, c1, v5-fast …
const MODEL_TOKEN = /\b[a-z]\d+(?:\.\d+)*(?:-[a-z0-9]+)*\b/gi;

// Both callbacks of a source parse the same body; parse each body once.
const memo = (parse) => {
  const seen = new Map();
  return (body) => {
    if (!seen.has(body)) seen.set(body, parse(body));
    return seen.get(body);
  };
};
const spec = memo((body) => parseYaml(markdownExcerpt(body, { lang: 'yaml' })));

/**
 * The upload page's responses use YAML anchors (`&ref_0`), which parseYaml
 * refuses, so only its request body is parsed — the part the adapter sends.
 */
const uploadSpec = memo((body) => {
  const yaml = markdownExcerpt(body, { lang: 'yaml' });
  if (!yaml.split('\n').some((l) => l.trim() === `${UPLOAD}:`)) throw new Error(`endpoint ${UPLOAD} is not in the spec — renamed or removed upstream`);
  const block = yaml.match(/^( +)requestBody:\n((?:\1 +.*\n|[ \t]*\n)*)/m);
  if (!block) throw new Error(`POST ${UPLOAD}: no requestBody — endpoint restructured`);
  return { paths: { [UPLOAD]: { post: { requestBody: parseYaml(block[2]) } } } };
});

/** The request body schema's properties of one endpoint — merged across the
 * `anyOf`/`oneOf` branches its pages have used since 2026-10 (one branch per
 * request shape, beside an empty top-level `properties`). */
function requestProperties(doc, path) {
  const content = doc.paths?.[path]?.post?.requestBody?.content ?? {};
  const schema = Object.values(content)[0]?.schema ?? {};
  const branches = [schema, ...(schema.anyOf ?? []), ...(schema.oneOf ?? [])];
  const properties = Object.assign({}, ...branches.map((b) => b?.properties ?? {}));
  if (!Object.keys(properties).length) throw new Error(`POST ${path}: no request body properties — endpoint renamed or restructured`);
  return properties;
}

/** Accepted `model` values of one endpoint: the enum if PixVerse ever adds one, else those its description lists. */
function modelValues(body, path) {
  const model = requestProperties(spec(body), path).model;
  if (!model) throw new Error(`POST ${path}: no request body \`model\` property — endpoint renamed or restructured`);
  if (Array.isArray(model.enum)) return model.enum;
  return String(model.description ?? '').match(MODEL_TOKEN) ?? [];
}

/** Each request property's description, whitespace-collapsed: PixVerse's per-model rules. */
const descriptions = (doc, path) =>
  Object.entries(requestProperties(doc, path))
    .filter(([, p]) => p?.description)
    .map(([name, p]) => `${name}: ${String(p.description).replace(/\s+/g, ' ').trim()}`)
    .join('\n');

const typings = (doc, path, ours) =>
  `# request property descriptions\n${descriptions(doc, path)}\n\n` + openapiExcerpt(doc, { paths: [path], ours });

const endpoint = (key, slug, path) => ({
  key,
  url: `${DOCS}/${slug}.md`,
  expect: 'text',
  extract: (_md, body) => modelValues(body, path),
  snapshot: (_md, body, { ours }) => `# model values\n${modelValues(body, path).join('\n')}\n\n` + typings(spec(body), path, ours),
});

/**
 * The pricing page: the row that says what a credit costs, then every section
 * named after a model or Multi-Transition, but not its worked examples. Each is
 * a list of lines, its heading first.
 */
const priceSections = memo((md) => {
  const lines = (text) => text.split('\n').map((l) => plainText(l.replace(/\*\*/g, ''))).filter((l) => l && !/^\|[\s:|-]+\|$/.test(l));
  const credit = md.match(/^\| USD reference \|.*/m);
  const priced = md.split(/^(?=#{2,3} )/m).filter((s) => /^#{2,3} (?!.*examples)(?:PixVerse |Multi-Transition|[A-Z]\d)/.test(s)).map(lines);
  if (!credit || !priced.flat().some((l) => /^\|.*\$\d/.test(l))) throw new Error('no credit price and model tables — the pricing page was restructured');
  return [lines(credit[0]), ...priced];
});

const OFF_THE_PAGE = 'PixVerse\'s pricing page lists no rate for it since 2026-12: the row keeps the 45 credits its 5 s clip cost before (known-gaps.md)';

export default {
  provider: 'pixverse',
  models: {
    'pixverse/v4.5': 'v4.5',
    'pixverse/v5': 'v5',
    'pixverse/v3.5': 'v3.5',
    'pixverse/v6': 'v6',
    'pixverse/c1': 'c1',
    'pixverse/v6-max': 'v6-max',
    'pixverse/v7': 'v7',
    'pixverse/v5.6': 'v5.6',
    'pixverse/v5.5': 'v5.5',
    // Timed keyframes on POST /openapi/v2/video/multi_transition/generate.
    'pixverse/v5-multi-transition': 'v5',
  },
  // v5-multi-transition sends pixverse/v5's id to another endpoint: its typings
  // are that endpoint's schema, which the id search alone would take from v5's.
  typingsFrom: { 'pixverse/v5-multi-transition': ['multi-transition'] },
  unpublishedPrices: { 'pixverse/v4.5': OFF_THE_PAGE, 'pixverse/v3.5': OFF_THE_PAGE },
  sources: [
    // Page slugs as the docs index lists them (renamed 2026-10; img/ again 2026-12).
    endpoint('text-to-video', 'text-to-video-13016634e0', '/openapi/v2/video/text/generate'),
    endpoint('image-to-video', 'image-to-video-13016633e0', '/openapi/v2/video/img/generate'),
    endpoint('transition', 'first-and-last-frame-video-43051213e0', '/openapi/v2/video/transition/generate'),
    endpoint('fusion', 'reference-to-video-fusion-43051214e0', '/openapi/v2/video/fusion/generate'),
    endpoint('multi-transition', 'multi-transition-video-43051215e0', '/openapi/v2/video/multi_transition/generate'),
    {
      // Reference-image upload (no model): the endpoint, so a rename fails here.
      key: 'upload-image',
      index: true,
      url: `${DOCS}/upload-image-13016631e0.md`,
      expect: 'text',
      extract: (_md, body) => Object.keys(uploadSpec(body).paths),
      snapshot: (_md, body) => typings(uploadSpec(body), UPLOAD, []),
    },
    {
      key: 'pricing',
      index: true,
      prices: ['pixverse/v5', 'pixverse/v5-multi-transition', 'pixverse/v5.5', 'pixverse/v5.6', 'pixverse/v6', 'pixverse/v6-max', 'pixverse/c1', 'pixverse/v7'],
      url: `${DOCS}/pixverse-api-pricing-2394995m0.md`,
      expect: 'text',
      extract: (_md, body) => priceSections(body).slice(1).map(([heading]) => heading.replace(/^#+ /, '')),
      snapshot: (_md, body) => priceSections(body).flat().join('\n') + '\n',
    },
    {
      // Generation endpoint pages: a new endpoint page shows up here.
      key: 'pages',
      index: true,
      url: `${DOCS}/llms.txt`,
      expect: 'text',
      extract: /^- API +> Core Capabilities \[[^\]]*\]\(https:\/\/docs\.platform\.pixverse\.ai\/([\w-]+)\.md\)/gm,
    },
  ],
  acknowledged: [
    { id: 'v4', reason: 'skipped 2026-12-23: served, but the pricing page lists no rate for it ("no public rate is provided"), so litegen cannot bill it' },
    { id: 'v5-fast', reason: 'skipped 2026-12-23: served, but no price or capability entry is published for it, so litegen cannot bill it' },
  ],
};
