// Recraft — three views of the generation endpoint our adapter calls (POST
// /v1/images/generations, body `model`; GET /v1/users/me is only a health
// check), plus the docs index. Recraft's image tools are endpoints of their
// own, `POST /v1/images/<tool>`; each is an id here (`images/<tool>`), so a new
// tool surfaces as a new model does, with the schemas of those we call in the
// openapi excerpt:
//  • openapi: the OpenAPI spec the API host serves behind its Swagger UI
//    (docs/api-reference/swagger → external.api.recraft.ai/doc →
//    doc/ui/?spec=external-api.yaml → doc/spec/external-api.yaml). It is YAML,
//    read by extract.mjs's strict block-YAML reader (the drift core has no
//    YAML dependency), then excerpted like any other OpenAPI spec. Its `model`
//    enum lags the docs (it had no recraftv4_1_flash on 2026-10-12).
//  • models: the docs' one-page API summary for agents (agents.md). Its
//    "Models" table is the docs' list of every `model` value, with output,
//    price and prompt limit; the snapshot keeps that table, the per-family
//    parameter-support table, the Generate image field and exact-size tables,
//    and the two tables of image tools with their fields and prices.
//  • endpoints: the docs' markdown twin of the Endpoints page — the "Generate
//    image" parameter table (names, types/defaults, per-model compatibility).
//    Its `model` row stopped listing values in 2026-10 (it links the All
//    models page instead), so its only id is the documented default.
//  • pages: llms.txt's per-model API pages, so a new model family shows up.
// Mapping mirrors litegen-core/src/providers/image/recraft.rs (strip `recraft/`).
import { openapiModelIds, openapiExcerpt, parseYaml } from '../extract.mjs';

const ENDPOINTS = ['/v1/images/generations'];
// The tools the adapter calls, by the id each has here.
const TOOLS = {
  'recraft/remove-background': 'images/removeBackground',
  'recraft/replace-background': 'images/replaceBackground',
  'recraft/inpaint': 'images/inpaint',
  'recraft/generate-background': 'images/generateBackground',
  'recraft/outpaint': 'images/outpaint',
  'recraft/erase-region': 'images/eraseRegion',
  // `version` v1 (the default) and v1_pro.
  'recraft/vectorize': 'images/vectorize',
  'recraft/vectorize-pro': 'images/vectorize',
  'recraft/upscale-crisp': 'images/crispUpscale',
  'recraft/upscale-creative': 'images/creativeUpscale',
  'recraft/enhance-details': 'images/enhance',
  'recraft/remix': 'images/variateImage',
};
const IMAGE_TO_IMAGE = 'images/imageToImage';
const calledTools = [...new Set([...Object.values(TOOLS), IMAGE_TO_IMAGE])].map((id) => `/v1/${id}`);
const DOCS = 'https://www.recraft.ai/docs/api-reference';

// Both callbacks of the openapi source parse the same body; parse it once.
let cached = { body: null, doc: null };
const spec = (body) => {
  if (cached.body !== body) cached = { body, doc: parseYaml(body) };
  return cached.doc;
};

/** The text under the first heading matching `start`, up to the next heading matching `end`. */
function slice(text, start, end, page) {
  const from = text.search(start);
  if (from < 0) throw new Error(`no ${start} heading — the ${page} page was restructured`);
  const rest = text.slice(from).replace(start, '');
  const to = rest.search(end);
  return to < 0 ? rest : rest.slice(0, to);
}

const cells = (line) => line.split(/(?<!\\)\|/).slice(1, -1).map((c) => c.trim());

/** Every pipe table in `text`, each as { header, rows } of trimmed cells (the |-|-| rule dropped). */
function tables(text) {
  const out = [];
  let lines = [];
  for (const line of [...text.split('\n'), '']) {
    if (line.startsWith('|')) {
      lines.push(cells(line));
      continue;
    }
    if (lines.length) {
      const [header, , ...rows] = lines;
      out.push({ header, rows });
      lines = [];
    }
  }
  return out;
}

const asObjects = ({ header, rows }) => rows.map((r) => Object.fromEntries(header.map((h, k) => [h, r[k] ?? ''])));

/** The rows of the Endpoints page's "Generate image" → "Parameters" table, as { column header: cell } objects. */
function generateImageParams(md) {
  const params = slice(slice(md, /^## Generate image[ \t]*$/m, /^## /m, 'Endpoints'), /^### Parameters[ \t]*$/m, /^#{2,3} /m, 'Endpoints');
  const [table] = tables(params);
  if (!table?.header.includes('Parameter')) throw new Error('Generate image parameters table has no Parameter column');
  return asObjects(table);
}

// agents.md: the "## Models" section opens with the model table, whose first
// column is headed `model`; the "## Generate image" section holds the field
// and exact-size tables.
const agentsSection = (md, heading) => slice(md, new RegExp(`^## ${heading}[ \\t]*$`, 'm'), /^## /m, 'agents');

/**
 * The `model` values of agents.md's Models table: every backticked token of
 * the first column (the id, then any alias it names, e.g. "`recraftv4_1_flash`
 * (alias `recraftv4_1_flash_raster`)"). A cell that does not open with a
 * backticked id means the table was rewritten into prose, so it throws rather
 * than reading words out of a sentence.
 */
function modelTableIds(md) {
  const table = tables(agentsSection(md, 'Models'))[0];
  if (table?.header[0] !== '`model`') throw new Error('agents.md "Models" section no longer opens with a `model` table');
  return table.rows.flatMap((r) => {
    if (!/^`[^`]+`/.test(r[0])) throw new Error(`agents.md Models table row is not a model id: ${r[0].slice(0, 60)}`);
    const ids = [...r[0].matchAll(/`([^`]+)`/g)].map((m) => m[1]);
    const bad = ids.find((id) => !/^[a-z][a-z0-9_.-]*$/.test(id));
    if (bad) throw new Error(`agents.md Models table has a non-id value \`${bad}\``);
    return ids;
  });
}

/** agents.md's typings tables, cell for cell, minus the prose "Notes" column. */
function agentsTables(md) {
  const out = [];
  for (const heading of ['Models', 'Generate image', 'Edit an image', 'Process an image']) {
    for (const { header, rows } of tables(agentsSection(md, heading))) {
      const keep = header.map((h, k) => (h === 'Notes' ? -1 : k)).filter((k) => k >= 0);
      out.push(`# ${heading}: ${keep.map((k) => header[k]).join(' | ')}`);
      for (const r of rows) out.push(keep.map((k) => r[k] ?? '').join(' | '));
      out.push('');
    }
  }
  return out.join('\n');
}

export default {
  provider: 'recraft',
  models: {
    // Image to image too, on V3 (its price: "The image-to-image price is for V3.").
    'recraft/recraftv3': ['recraftv3', IMAGE_TO_IMAGE],
    'recraft/recraftv3_vector': ['recraftv3_vector', IMAGE_TO_IMAGE],
    'recraft/recraftv2': 'recraftv2',
    'recraft/recraftv4_1': 'recraftv4_1',
    'recraft/recraftv4_1_flash_v2': 'recraftv4_1_flash_v2',
    'recraft/recraftv4_1_pro': 'recraftv4_1_pro',
    'recraft/recraftv4_1_vector': 'recraftv4_1_vector',
    'recraft/recraftv4_1_pro_vector': 'recraftv4_1_pro_vector',
    'recraft/recraftv2_vector': 'recraftv2_vector',
    // Carried 2026-12-23: V4, the predictability-tuned V4.1 Utility, V4 Styles.
    'recraft/recraftv4': 'recraftv4',
    'recraft/recraftv4_vector': 'recraftv4_vector',
    'recraft/recraftv4_pro': 'recraftv4_pro',
    'recraft/recraftv4_pro_vector': 'recraftv4_pro_vector',
    'recraft/recraftv4_1_utility': 'recraftv4_1_utility',
    'recraft/recraftv4_1_utility_vector': 'recraftv4_1_utility_vector',
    'recraft/recraftv4_1_utility_pro': 'recraftv4_1_utility_pro',
    'recraft/recraftv4_1_utility_pro_vector': 'recraftv4_1_utility_pro_vector',
    'recraft/recraftv4_styles': 'recraftv4_styles',
    'recraft/recraftv4_styles_vector': 'recraftv4_styles_vector',
    'recraft/recraftv4_styles_pro': 'recraftv4_styles_pro',
    'recraft/recraftv4_styles_pro_vector': 'recraftv4_styles_pro_vector',
    ...TOOLS,
  },
  sources: [
    {
      key: 'openapi',
      url: 'https://external.api.recraft.ai/doc/spec/external-api.yaml',
      expect: 'text',
      extract: (_text, body) => [
        ...openapiModelIds(spec(body), { paths: ENDPOINTS }),
        ...Object.entries(spec(body).paths)
          .filter(([path, ops]) => ops.post && /^\/v1\/images\/(?!generations(?:\/|$))[^/]+$/.test(path))
          .map(([path]) => path.replace('/v1/', '')),
      ],
      snapshot: (_text, body, { ours }) =>
        `# endpoints\n${Object.keys(spec(body).paths).sort().join('\n')}\n\n` +
        openapiExcerpt(spec(body), { paths: [...ENDPOINTS, ...calledTools], ours }),
    },
    {
      key: 'models',
      prices: true,
      url: `${DOCS}/agents.md`,
      expect: 'text',
      extract: (_md, body) => modelTableIds(body),
      snapshot: (_md, body) => agentsTables(body),
    },
    {
      key: 'endpoints',
      url: `${DOCS}/endpoints.md`,
      expect: 'text',
      // The `model` row's documented default ("string or null, default is `recraftv4_1`").
      extract: (_md, body) => {
        const row = generateImageParams(body).find((r) => r.Parameter.replace(/\\/g, '') === 'model');
        if (!row) throw new Error('Generate image parameters table has no `model` row');
        const fallback = (row.Type ?? '').match(/\bdefault is `([^`]+)`/);
        if (!fallback) throw new Error('Generate image `model` row no longer names a default');
        return [fallback[1]];
      },
      // Parameter names, types/defaults and allowed values; the Description column is prose.
      snapshot: (_md, body) =>
        generateImageParams(body)
          .map((r) => [r.Parameter, r.Type, r.Compatibility].join(' | '))
          .join('\n'),
    },
    {
      key: 'pages',
      index: true,
      url: 'https://www.recraft.ai/docs/llms.txt',
      expect: 'text',
      extract: /\/docs\/api-reference\/models\/[\w.-]+\.md/g,
    },
  ],
  acknowledged: [
    {
      pattern: /_raster$/,
      reason:
        'explicit-raster spelling of the undecorated id (docs: "every raster model also accepts a `_raster` alias of the same model"); the OpenAPI enum and the agents.md Models table list these',
    },
  ],
};
