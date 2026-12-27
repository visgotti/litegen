// Kling — the official API docs (app.klingai.com/…/document-api) are a JS app,
// but every page has an LLM markdown twin at kling.ai/document-api/<page>.md,
// indexed by kling.ai/document-api/llms.txt (the old
// app.klingai.com/global/dev/document-api/llms.txt 301s to it since 2026-11,
// with the same content). Each API page's
// "## Create Task" section names its endpoint (`- Method:` / `- Path:`) and
// carries a Request Body table plus "Request Body Field Notes", which hold the
// per-model limits the table cannot (prompt length, "Only kling-v2-1 supports
// this parameter", "first + last frame only supports 1080p").
//
// Kling runs two API designs side by side (get-started/authentication.md; API
// Updates 2026-07-15: "The legacy API will continue to be available with no
// current plans for deprecation"):
//   legacy  POST /v1/<endpoint>, model in the body as `model_name`.
//           The image adapter's /v1/images/generations is still documented
//           in this design, now with "Auth: `Authorization: Bearer <API_KEY>`".
//   new     POST /<endpoint>/<model>, model in the path, API key only. The
//           video adapter speaks this design since 2026-11-03 (POST
//           /text-to-video/<model>, /image-to-video/<model>, and since
//           2026-12-23 /omni-video/<model>; GET /tasks), the image adapter
//           since 2026-12-23 for the models with no legacy id we use (POST
//           /image-generation/<model>).
//   Both adapters authenticate with the API key ("API Key authentication must
//   be used to call Kling AI API"); the AK/SK JWT is legacy-only.
// Images: the legacy /v1/images/generations page is still published, so its
// `model_name` enum is the id list for Image 2.1 and 3.0. Image 3.0's own page
// moved to the new design on 2026-12-01 ("The legacy API will remain available,
// and there are currently no plans to discontinue it"), as did 3.0 Omni's and
// O1's. Video: Kling deleted the legacy /v1/videos/text2video and
// /v1/videos/image2video docs together with the Kling 1.6 / 2.1 pages that
// carried them (both retired 2026-09-15). Every video model's page now
// documents only the new API, so video ids are the new API's path models
// (`/text-to-video/kling-2.6`), and each carried video model's typings evidence
// is its own page's request body.
// Image ids of the new design keep their endpoint (`image-generation/kling-4.0`):
// Image 4.0 and Video 4.0 share the path model `kling-4.0`.
//   images      POST /v1/images/generations (the Image 2.1 page)
//   image-<ver> POST /image-generation/<model>: every image page on the new design
//   t2v-<ver>, i2v-<ver>  POST /text-to-video/<model>, /image-to-video/<model>:
//               every text/image-to-video page Kling publishes, so an uncarried
//               model on it surfaces as `new`
//   omni-<ver>  POST /omni-video/<model>: every omni page (reference images; the
//               only endpoint of 3.0 Omni and O1)
//   capability-video, capability-image  index: the capability maps, which the
//               request bodies defer to for per-model support ("Different model
//               versions support varying ranges") and models/kling.yaml cites
//   prices-video, prices-image  index: every Kling model's rows of the price
//               pages models/kling.yaml quotes
//   pages       index: the video/image API pages in llms.txt, without their
//               per-operation sub-pages (create-…, query-…) — a new model
//               family's page (e.g. a future `video/5-0/text-to-video`) shows up
//               here first; give it a source of its own
// The old image-2-0 / image-1-5 lifecycle sources watched those pages for their
// 2026-09-15 retirement notice; Kling deleted the pages on retirement, as they
// anticipated. The retired models now surface as `missing` instead.

const DOCS = 'https://kling.ai/document-api';

const cells = (row) => row.split('|').slice(1, -1).map((c) => c.trim());
const backticked = (s) => [...s.matchAll(/`([^`]+)`/g)].map((m) => m[1]);

/** Lines under `## <heading>` up to the next `## ` heading. */
function section(md, heading) {
  const lines = md.split('\n');
  const start = lines.findIndex((l) => l.trim() === `## ${heading}`);
  if (start < 0) throw new Error(`no "## ${heading}" section — the page was restructured`);
  const end = lines.findIndex((l, i) => i > start && /^## /.test(l));
  return lines.slice(start + 1, end < 0 ? undefined : end);
}

/** The first markdown table in `lines`, rendered without its prose Description column. */
function table(lines) {
  const rows = [];
  const start = lines.findIndex((x) => x.startsWith('|'));
  for (const l of start < 0 ? [] : lines.slice(start)) {
    if (!l.startsWith('|')) break;
    rows.push(cells(l));
  }
  if (rows.length < 3) throw new Error('empty table — the page was restructured');
  const keep = rows[0].map((h, i) => (h === 'Description' ? -1 : i)).filter((i) => i >= 0);
  return rows.map((c) => `| ${keep.map((i) => c[i] ?? '').join(' | ')} |`);
}

/** The "## Create Task" section and the endpoint it documents ("POST /v1/…"). */
function createTask(md) {
  const lines = section(md, 'Create Task');
  const field = (name) => lines.find((l) => l.startsWith(`- ${name}:`))?.match(/`([^`]+)`/)?.[1];
  return { lines, endpoint: `${field('Method')} ${field('Path')}` };
}

/** The Request Body table of the Create Task section. */
function requestBody(task) {
  const start = task.lines.findIndex((l) => l.trim() === '### Request Body');
  if (start < 0) throw new Error('no "### Request Body" table — the page was restructured');
  const end = task.lines.findIndex((l, i) => i > start && /^#/.test(l));
  return task.lines.slice(start + 1, end < 0 ? undefined : end);
}

/** "Request Body Field Notes" bullets (and quoted rules), minus fenced JSON examples. */
function fieldNotes(task) {
  const start = task.lines.findIndex((l) => l.trim() === '#### Request Body Field Notes');
  if (start < 0) return [];
  const out = [];
  let fenced = false;
  for (const l of task.lines.slice(start + 1)) {
    if (/^#{1,4} /.test(l)) break;
    const fences = (l.match(/```/g) ?? []).length;
    if (fenced || fences) {
      if (fences % 2) fenced = !fenced;
      continue;
    }
    const t = l.replace(/\s+$/, '');
    if (/^\s*- /.test(t) || /^\s*>\s*\S/.test(t)) out.push(t);
  }
  return out;
}

/** Retirement / deprecation notices (blockquotes) above the first section. */
const notices = (md) => {
  const head = md.split('\n## ')[0];
  const found = head.split('\n').filter((l) => /^>\s/.test(l) && /retire|deprecat|offline|discontinu/i.test(l));
  return found.length ? found.map((l) => l.trim()).join('\n') : '(no retirement notice)';
};

/** Retirement notice + Request Body table (no Description column) + field notes. */
const typings = (md, task) =>
  [
    `# notice\n${notices(md)}`,
    `# ${task.endpoint} request body\n${table(requestBody(task)).join('\n')}`,
    `# field notes\n${fieldNotes(task).join('\n') || '(none)'}`,
  ].join('\n\n') + '\n';

/** A legacy-design page: ids are the `model_name` enum of `endpoint`'s Request Body. */
const legacyPage = (key, page, endpoint) => {
  const task = (md) => {
    const t = createTask(md);
    if (t.endpoint !== endpoint) throw new Error(`page documents ${t.endpoint}, expected ${endpoint} — the page moved to another API`);
    return t;
  };
  return {
    key,
    url: `${DOCS}/api/${page}.md`,
    expect: 'text',
    extract: (md) => {
      const row = table(requestBody(task(md))).map((l) => cells(l)).find((c) => c[0] === '`model_name`');
      if (!row) throw new Error('no `model_name` row in the Request Body table');
      return backticked(row[4] ?? '');
    },
    snapshot: (md) => typings(md, task(md)),
  };
};

/**
 * A new-design page: the id is the model in its `POST /<family>/<model>` path,
 * or the whole path for an image page (Image 4.0 and Video 4.0 are both
 * `kling-4.0`).
 */
const pathPage = (key, page, family) => {
  const task = (md) => {
    const t = createTask(md);
    const m = t.endpoint.match(new RegExp(`^POST /${family}/(kling-[\\w.-]+)$`));
    if (!m) throw new Error(`page documents ${t.endpoint}, expected POST /${family}/<model> — the page moved to another API`);
    return { ...t, model: family === 'image-generation' ? `${family}/${m[1]}` : m[1] };
  };
  return {
    key,
    url: `${DOCS}/api/${page}.md`,
    expect: 'text',
    extract: (md) => [task(md).model],
    snapshot: (md) => typings(md, task(md)),
  };
};

/**
 * A capability map: its per-model tables, verbatim minus prose descriptions.
 * The lineup's section is "## Model Information" (it was "## Models" until
 * 2026-12): a row per model, its name first.
 */
const LINEUP = 'Model Information';
const capabilityMap = (key, page, tables) => ({
  key,
  index: true,
  url: `${DOCS}/guides/capability-map/${page}.md`,
  expect: 'text',
  extract: (md) => table(section(md, LINEUP)).slice(2).map((l) => cells(l)[0].toLowerCase().replace(/\s+/g, '-')),
  snapshot: (md) => [LINEUP, ...tables].map((t) => `# ${t}\n${table(section(md, t)).join('\n')}`).join('\n\n') + '\n',
});

/** Every table row on a price page whose model is a Kling model (not Avatar, Lip Sync, …), under its header. */
function klingPrices(md) {
  const out = [];
  let header = null;
  for (const l of md.split('\n')) {
    if (!l.startsWith('|')) header = null;
    else if (!header) header = l;
    else if (/^\| Kling /.test(l)) {
      if (!out.includes(header)) out.push(header);
      out.push(l);
    }
  }
  if (!out.length) throw new Error('no Kling model in a price table — the page was restructured');
  return out;
}
const prices = (key, page) => ({
  key,
  prices: Object.keys(MODELS).filter((id) => id.startsWith('kling/video-') === (page === 'video')),
  index: true,
  url: `${DOCS}/pricing/base/${page}.md`,
  expect: 'text',
  extract: (md) => klingPrices(md).filter((l) => /^\| Kling /.test(l)).map((l) => cells(l)[0].toLowerCase().replace(/\s+/g, '-')),
  snapshot: (md) => klingPrices(md).join('\n') + '\n',
});

/** The API pages in llms.txt, one per capability: not their create-…/query-… sub-pages. */
const apiPages = (md) =>
  [...md.matchAll(/\/document-api\/api\/((?:video|image)\/[\w./-]+?)\.md/g)]
    .map((m) => m[1])
    .filter((p) => !/\/(?:create|query|delete|init|add|clear|preview|identify)-[\w-]+$/.test(p));

// Image ids: the legacy `model_name` the image adapter sends
// (litegen-core/src/providers/image/kling.rs resolve_model strips `kling/`),
// or the path of the current design (image/kling.rs `path_model`).
// Video ids: the current API's path model, which the video adapter sends
// (video/kling.rs `path_model`, since 2026-11-03). The path namespace also
// separates the ids the legacy API shared across endpoints (kling-v3 was
// both Image 3.0 and Video 3.0), so a retired video model can show as missing.
const MODELS = {
  'kling/kling-v2-1': 'kling-v2-1',
  'kling/kling-v3': 'kling-v3',
  'kling/kling-v4': 'image-generation/kling-4.0',
  'kling/kling-v3-omni': 'image-generation/kling-3.0-omni',
  'kling/kling-image-o1': 'image-generation/kling-image-o1',
  'kling/video-kling-v2-5-turbo': 'kling-2.5-turbo',
  'kling/video-kling-v2-6': 'kling-2.6',
  'kling/video-kling-v3': 'kling-3.0',
  'kling/video-kling-v3-turbo': 'kling-3.0-turbo',
  'kling/video-kling-v3-omni': 'kling-3.0-omni',
  'kling/video-kling-o1': 'kling-o1',
  'kling/video-kling-v4': 'kling-4.0',
  'kling/video-kling-v4-flash': 'kling-4.0-flash',
  'kling/video-kling-v4-5-preview': 'kling-4.5-preview',
};

export default {
  provider: 'kling',
  models: MODELS,
  sources: [
    legacyPage('images', 'image/2-1/image-generation', 'POST /v1/images/generations'),
    pathPage('image-3-0', 'image/3-0-omni/image-generation', 'image-generation'),
    pathPage('image-3-0-omni', 'image/3-0-omni/image-omni', 'image-generation'),
    pathPage('image-o1', 'image/o1/image-generation', 'image-generation'),
    pathPage('image-4-0', 'image/4-0/image-generation', 'image-generation'),
    pathPage('t2v-2-5-turbo', 'video/2-5-turbo/text-to-video', 'text-to-video'),
    pathPage('i2v-2-5-turbo', 'video/2-5-turbo/image-to-video', 'image-to-video'),
    pathPage('t2v-2-6', 'video/2-6/text-to-video', 'text-to-video'),
    pathPage('i2v-2-6', 'video/2-6/image-to-video', 'image-to-video'),
    pathPage('t2v-3-0', 'video/3-0-omni/text-to-video', 'text-to-video'),
    pathPage('i2v-3-0', 'video/3-0-omni/image-to-video', 'image-to-video'),
    pathPage('t2v-3-0-turbo', 'video/3-0-turbo/text-to-video', 'text-to-video'),
    pathPage('i2v-3-0-turbo', 'video/3-0-turbo/image-to-video', 'image-to-video'),
    pathPage('t2v-4-0', 'video/4-0/text-to-video', 'text-to-video'),
    pathPage('i2v-4-0', 'video/4-0/image-to-video', 'image-to-video'),
    pathPage('t2v-4-0-flash', 'video/4-0-flash/text-to-video', 'text-to-video'),
    pathPage('i2v-4-0-flash', 'video/4-0-flash/image-to-video', 'image-to-video'),
    pathPage('t2v-4-5-preview', 'video/4-5-preview/text-to-video', 'text-to-video'),
    pathPage('i2v-4-5-preview', 'video/4-5-preview/image-to-video', 'image-to-video'),
    pathPage('omni-3-0', 'video/3-0-omni/video-omni', 'omni-video'),
    pathPage('omni-o1', 'video/o1/video-omni', 'omni-video'),
    pathPage('omni-4-0', 'video/4-0/video-omni', 'omni-video'),
    pathPage('omni-4-0-flash', 'video/4-0-flash/video-omni', 'omni-video'),
    capabilityMap('capability-video', 'video', ['Text to Video', 'Image to Video', 'Omni Reference']),
    capabilityMap('capability-image', 'image', ['Single Image Generation', 'Reference and Control']),
    prices('prices-video', 'video'),
    prices('prices-image', 'image'),
    {
      key: 'pages',
      index: true,
      url: 'https://kling.ai/document-api/llms.txt',
      expect: 'text',
      extract: apiPages,
    },
  ],
  // kling-v1, kling-v2-master, kling-v2-1-master and kling-v2-new (skipped
  // 2026-09-11: retiring 2026-09-15) retired and left every source with the
  // legacy video docs, so their acknowledgements are gone too.
  acknowledged: [
    {
      id: 'image-generation/kling-3.0',
      reason: 'Image 3.0, carried as kling/kling-v3 through the legacy /v1/images/generations (`model_name` kling-v3), which Kling keeps and which alone takes a negative prompt (2026-12-23)',
    },
  ],
};
