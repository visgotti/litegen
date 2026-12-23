// Google (Gemini API) — the docs site's markdown twins (`<page>.md`) plus the
// API's public discovery document; the list-models API needs a key. The docs
// live on aistudio.google.com/docs since 2026-11 (ai.google.dev/gemini-api/docs
// redirects there), and since 2026-12 their tables are HTML (see `markdown`).
//   models           the "Generative media models" table of the models overview
//                    (every endpoint id in that section: the section is the scope,
//                    so a new media family — e.g. `genie-4` — cannot slip past a
//                    name filter)
//   veo              the Veo guide: model codes, the request-parameter table, the
//                    request keys its REST samples send and the per-model limits
//                    (it documents the `:predictLongRunning` surface we call)
//   image-generation the generateContent image guide ("Nano Banana"): the
//                    aspect-ratio × size tables, the reference-image limits, the
//                    `imageConfig.background` values, the upscale and hard-mask
//                    rules and the request keys its REST samples send
//   discovery        index: the v1beta discovery document — the methods our
//                    adapters call (generateContent, predictLongRunning, predict)
//                    and the request schemas they fill (GenerationConfig,
//                    ImageConfig, ResponseFormatConfig.image, Part, ImageMetadata,
//                    Blob/FileData); Veo's instances/parameters are untyped there
//                    (`any`), so the veo guide stays the evidence for those
//   imagen           the Imagen model card — the overview abbreviates the
//                    family to `imagen-4.0-generate`, the card has real ids.
//                    Imagen 4 is shut down (overview: "Imagen 4 (Shut down)");
//                    when Google deletes the card this source 404s — drop it then
//   lifecycle        index: the deprecations table rows for our models, so a
//                    newly announced shutdown date shows up as a changed snapshot
//   pages            index: image/video/world docs pages listed in llms.txt
// Mapping mirrors litegen-core/src/providers/image/google.rs `resolve_model`
// and video/google.rs `resolve_model` (strip `google/`; the id is the
// `models/{id}:generateContent` / `:predictLongRunning` path segment; the
// upscale row is Nano Banana 3 with `imageConfig.task: UPSCALE`). The image
// adapter's Imagen `:predict` branch is unreachable for carried models
// (`resolve_model` never yields an `imagen-*` id).

import { shutDownIds } from '../extract.mjs';

const DOCS = 'https://aistudio.google.com/docs';
const DISCOVERY = 'https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta';

// Image/video/world generation ids only — the deprecations page lists many text/audio LLMs.
const MEDIA_ID = /^(?:gemini-[\w.-]*(?:image|nano-banana)[\w.-]*|gemini-omni[\w.-]*|imagen-[\w.-]+|veo-[\w.-]+|genie-[\w.-]+)$/;

const TAG_ROW = /<tr\b[^>]*>([\s\S]*?)<\/tr>/g;
const TAG_CELL = /<t[hd]\b[^>]*>([\s\S]*?)<\/t[hd]>/g;
/** A tab's label: a short line of its own ("REST", "C#", "Veo 3 (Deprecated)"). */
const TAB = /^[A-Za-z0-9][\w .+#()/-]{0,59}$/;

/**
 * A docs page as plain markdown the extractors can read. As served since
 * 2026-12: tables are HTML with markdown inside the cells (some are pipe
 * tables), headings end in `{#id .class}`, a tab is its bare label on a line of
 * its own above the block it titles, and a code sample's `# comment` starts its
 * line. Gives pipe tables, bare headings, a tab as a `####` heading, and those
 * comments indented so none reads as a heading.
 */
export function markdown(md) {
  const lines = String(md).split('\n');
  const out = [];
  const cell = (c) => c.replace(/\s+/g, ' ').trim().replace(/\|/g, '\\|');
  const pipes = (r) => `| ${r.join(' | ')} |`;
  let fence = null;
  for (let i = 0; i < lines.length; i++) {
    const l = lines[i];
    const t = l.trim();
    const ticks = t.match(/^`{3,}/)?.[0];
    if (fence) {
      if (t === ticks && ticks.length >= fence.length) fence = null;
      out.push(l.startsWith('#') ? ` ${l}` : l);
    } else if (ticks) {
      fence = ticks;
      out.push(l);
    } else if (t === '<table>') {
      const html = [];
      while (++i < lines.length && lines[i].trim() !== '</table>') html.push(lines[i]);
      const [head, ...body] = [...html.join('\n').matchAll(TAG_ROW)].map((r) => [...r[1].matchAll(TAG_CELL)].map((c) => cell(c[1])));
      if (head) out.push(pipes(head), pipes(head.map(() => '---')), ...body.map(pipes));
    } else if (/^#+ /.test(l)) {
      out.push(l.replace(/\s*\{#[^}]*\}\s*$/, ''));
    } else if (/^\|(?:\s*:?-+:?\s*\|)+$/.test(t)) {
      out.push(pipes(cells(t).map(() => '---'))); // whatever its alignment marks
    } else {
      const next = lines.slice(i + 1).find((x) => x.trim())?.trim() ?? '';
      const alone = !lines[i - 1]?.trim() && !lines[i + 1]?.trim();
      out.push(alone && TAB.test(t) && /^(?:```|\||<table>$)/.test(next) ? `#### ${t}` : l);
    }
  }
  return out.join('\n');
}

/** Lines under the `heading` line, up to the next heading at the same or a higher level. */
function section(md, heading) {
  const lines = md.split('\n');
  const is = (l) => (heading instanceof RegExp ? heading.test(l.trim()) : l.trim() === heading);
  const start = lines.findIndex(is);
  if (start < 0) throw new Error(`section "${heading}" not found — the page was restructured`);
  const level = lines[start].trim().match(/^#+/)[0].length;
  const end = lines.findIndex((l, i) => i > start && /^#+ /.test(l) && l.match(/^#+/)[0].length <= level);
  return lines.slice(start + 1, end < 0 ? undefined : end);
}

const cells = (row) => row.split(/(?<!\\)\|/).slice(1, -1).map((c) => c.trim());
const backticked = (s) => [...s.matchAll(/`([^`\s]+)`/g)].map((m) => m[1]);

/** Ids in the "Model code" rows (`| Model code | **Gemini API** `a` `b` |`) of a section. */
const modelCodes = (lines) => lines.filter((l) => /^\|\s*Model code\s*\|/.test(l)).flatMap(backticked);

/**
 * The image-generation page's "Model selection" bullets — `**Nickname**: The
 * [Model name](…) model (`id`).`, wrapped over several lines — as `model-id —
 * Nickname / Model name`. Its tables are headed by those names only, so this is
 * what ties them to an id.
 */
function modelSelection(md) {
  const text = section(md, '## Model selection').join(' ');
  const rows = [...text.matchAll(/\*\*([^*]+?)\*\*:\s*The\s+\[([^\]]+)\]\([^)]*\)\s+model\s+\(`([^`]+)`\)/g)]
    .map(([, nickname, name, id]) => `${id} — ${nickname.trim()} / ${name.trim()}`);
  if (rows.length === 0) throw new Error('"## Model selection" lists no `model-id` bullets — the page was restructured');
  return rows.join('\n');
}

/** Tables in a line range, each preceded by the heading it sits under. */
function tablesWithHeadings(lines) {
  const out = [];
  let heading = null;
  for (const l of lines) {
    if (/^#+ /.test(l)) heading = l.trim();
    else if (l.startsWith('|')) {
      if (heading) out.push('', heading);
      heading = null;
      out.push(l.trim());
    }
  }
  if (out.length === 0) throw new Error('no tables in the section — the page was restructured');
  return out.join('\n').trim() + '\n';
}

/** A section's first list, each bullet on one line however it wraps; `label` is a line the list must follow. */
function bullets(lines, label) {
  const start = label ? lines.findIndex((l) => l.trim() === label) + 1 : 0;
  if (label && start === 0) throw new Error(`"${label}" not found — the page was restructured`);
  const out = [];
  for (const l of lines.slice(start)) {
    if (/^\* /.test(l)) out.push(l.trim());
    else if (/^\s+\S/.test(l) && out.length) out[out.length - 1] += ` ${l.trim()}`;
    else if (l.trim() && (out.length || label)) break;
  }
  if (out.length === 0) throw new Error(`no list ${label ? `after "${label}"` : 'in the section'} — the page was restructured`);
  return out.join('\n') + '\n';
}

/**
 * Keys the page's REST samples send (sorted, unique): a new or renamed request
 * field changes this list. A sample is JSON in a curl body, or a jq program,
 * which writes its keys bare (`imageMetadata: {referenceType: "MASK"}`).
 */
function restKeys(md) {
  const keys = new Set();
  let inRest = false;
  let inCode = false;
  for (const l of md.split('\n')) {
    if (/^#+ /.test(l)) inRest = /^#+ REST\s*$/.test(l);
    else if (/^\s*```/.test(l)) inCode = !inCode;
    else if (inRest && inCode) {
      for (const m of l.matchAll(/\\?"([A-Za-z_]\w*)\\?"\s*:/g)) keys.add(m[1]);
      for (const m of l.replace(/"(?:[^"\\]|\\.)*"/g, '""').matchAll(/(?:^|[{,])\s*([A-Za-z_]\w*):(?=\s)/g)) keys.add(m[1]);
    }
  }
  if (keys.size === 0) throw new Error('no REST samples found — the page was restructured');
  return [...keys].sort().join('\n') + '\n';
}

// ─── Discovery document ──────────────────────────────────────────────────────

// models.* methods the adapters call. predict is Imagen-only and unreachable
// for carried models, so its absence would not fail the source.
const CALLED = ['generateContent', 'predictLongRunning'];
const LISTED = [...CALLED, 'predict'];

// Request schemas the adapters fill → the properties to keep (null: all).
// `prose: true` keeps descriptions where they carry the allowed values
// (ImageConfig's aspectRatio / imageSize are plain strings) or the rule
// (ImageMetadata: one base image, a mask of its size).
const SCHEMAS = {
  GenerateContentRequest: { keep: ['contents', 'generationConfig'] },
  Content: { keep: ['parts'] },
  Part: { keep: ['text', 'inlineData', 'fileData', 'imageMetadata'] },
  Blob: {},
  FileData: {},
  ImageMetadata: { prose: true },
  GenerationConfig: {},
  ImageConfig: { prose: true },
  ResponseFormatConfig: { keep: ['image'] },
  ImageResponseFormat: {},
  PredictLongRunningRequest: {},
  PredictRequest: {},
};

/** One property's typing: type / $ref / items / enum / format / deprecated (+ description when asked). */
function typing(p, prose) {
  const out = {};
  for (const k of ['type', '$ref', 'format', 'enum', 'enumDeprecated', 'deprecated']) if (p[k] !== undefined) out[k] = p[k];
  if (p.items) out.items = typing(p.items, false);
  if (prose && p.description) out.description = p.description.replace(/\s+/g, ' ').trim();
  return out;
}

function discoveryExcerpt(doc) {
  const methods = doc.resources?.models?.methods ?? {};
  const lines = ['# models.* methods the adapters call'];
  for (const m of LISTED) {
    const x = methods[m];
    lines.push(x ? `${m}: ${x.httpMethod} ${x.path} ← ${x.request?.$ref ?? '(no body)'}` : `${m}: (absent)`);
  }
  const op = doc.resources?.models?.resources?.operations?.methods?.get;
  lines.push(`operations.get: ${op ? `${op.httpMethod} ${op.path}` : '(absent)'}`, '', '# request schemas');
  const out = {};
  for (const [name, { keep, prose }] of Object.entries(SCHEMAS)) {
    const s = doc.schemas?.[name];
    if (!s) throw new Error(`schema ${name} is not in the discovery document — renamed or removed upstream`);
    const props = s.properties ?? {};
    for (const k of keep ?? []) if (!props[k]) throw new Error(`${name}.${k} is not in the discovery document — renamed or removed upstream`);
    const names = (keep ?? Object.keys(props)).slice().sort();
    out[name] = Object.fromEntries(names.map((k) => [k, typing(props[k], prose)]));
  }
  return `${lines.join('\n')}\n${JSON.stringify(out, null, 2)}\n`;
}

export default {
  provider: 'google',
  models: {
    'google/gemini-nano-banana-3': 'gemini-nano-banana-3',
    'google/gemini-nano-banana-3-upscale': 'gemini-nano-banana-3',
    'google/gemini-3.1-flash-image': 'gemini-3.1-flash-image',
    'google/gemini-3.1-flash-lite-image': 'gemini-3.1-flash-lite-image',
    'google/gemini-2.5-flash-image': 'gemini-2.5-flash-image',
    'google/gemini-3-pro-image': 'gemini-3-pro-image',
    'google/gemini-nano-banana-2.1': 'gemini-nano-banana-2.1',
  },
  sources: [
    {
      key: 'models',
      url: `${DOCS}/models.md`,
      expect: 'text',
      // The Endpoint cell (the last) holds the id(s), in single or triple backticks.
      // A row marked "(Shut down)" lists a model that is gone (audit D2).
      extract: (raw) =>
        section(markdown(raw), '## Generative media models')
          .filter((l) => l.startsWith('|') && !/^\|\s*-/.test(l) && !/\(Shut down\)/i.test(l))
          .flatMap((l) => [...(cells(l).at(-1) ?? '').matchAll(/`+([^`]+)`+/g)].flatMap((m) => m[1].trim().split(/\s+/))),
    },
    {
      key: 'veo',
      url: `${DOCS}/veo.md`,
      expect: 'text',
      // The page still lists the previews its own banner says "was shut
      // down"; those are gone (audit D1).
      extract: (raw) => {
        const md = markdown(raw);
        const dead = new Set(shutDownIds(md.replace(/^> ?/gm, '')));
        return modelCodes(section(md, '## Model versions')).filter((id) => !dead.has(id));
      },
      snapshot: (raw, _body, _ctx, md = markdown(raw)) =>
        // The parameter table, first column cut to the parameter name (its prose varies).
        `${section(md, '## Veo API parameters and specifications')
          .filter((l) => l.startsWith('|'))
          .map((l) => {
            const [first, ...rest] = cells(l);
            return `| ${[backticked(first)[0] ?? first, ...rest].join(' | ')} |`;
          })
          .join('\n')}\n\n` +
        // Per-model input/output limits (prompt token cap), without the churning "Latest update" row.
        `# model versions\n${tablesWithHeadings(
          section(md, '## Model versions').filter((l) => !/^\|\s*Latest update\s*\|/.test(l)),
        )}\n` +
        `# request keys in the REST samples\n${restKeys(md)}`,
    },
    {
      key: 'image-generation',
      // The plain page documents the Interactions API (its REST samples send
      // `input`, `generation_config`); `?generate-content=true` is the
      // generateContent variant the image adapter calls and the YAML cites
      // (same tables, `contents` / `generationConfig.imageConfig` samples).
      url: `${DOCS}/image-generation.md?generate-content=true`,
      expect: 'text',
      // A version number after `gemini-` skips image file names like gemini-native-image.png;
      // `gemini-nano-banana-<n>` is the naming Google adopted with Nano Banana 2.1.
      extract: /\bgemini-(?:[\d.]+-[a-z0-9-]*image[a-z0-9-]*|nano-banana(?:-[a-z0-9]+(?:\.\d+)*)*)(?!\.(?:png|jpe?g|gif|webp|svg))/g,
      snapshot: (raw, _body, _ctx, md = markdown(raw)) =>
        `# models the page documents (the tables below are headed by their names)\n${modelSelection(md)}\n` +
        `# aspect ratio x size tables\n${tablesWithHeadings(section(md, '### Aspect ratios and image size'))}\n` +
        `# reference image limits\n${tablesWithHeadings(section(md, /^### Use up to \d+ reference images$/))}\n` +
        `# background values\n${tablesWithHeadings(section(md, '### Native alpha transparency'))}\n` +
        `# upscale rules\n${bullets(section(md, '#### Direct upsampling rules and billing'))}\n` +
        `# hard mask requirements\n${bullets(section(md, '### Hard mask-based editing'), '**Hard mask requirements:**')}\n` +
        `# request keys in the REST samples\n${restKeys(md)}`,
    },
    {
      key: 'discovery',
      index: true,
      url: DISCOVERY,
      expect: 'json',
      extract: (doc) => {
        const methods = doc.resources?.models?.methods ?? {};
        const gone = CALLED.filter((m) => !methods[m]);
        if (gone.length) throw new Error(`models.${gone.join(', models.')} not in the discovery document — renamed or removed upstream`);
        return LISTED.filter((m) => methods[m]);
      },
      snapshot: (doc) => discoveryExcerpt(doc),
    },
    {
      key: 'imagen',
      url: `${DOCS}/models/imagen.md`,
      expect: 'text',
      extract: (raw) => modelCodes(markdown(raw).split('\n')),
    },
    {
      key: 'lifecycle',
      index: true,
      url: `${DOCS}/deprecations.md`,
      expect: 'text',
      extract: (raw) =>
        markdown(raw).split('\n').filter((l) => l.startsWith('|')).map((l) => backticked(cells(l)[0] ?? '')[0]).filter((id) => id && MEDIA_ID.test(id)),
      // Only our models' rows: a new model surfaces as a new id elsewhere, not as churn here.
      snapshot: (raw, _body, { ours }, md = markdown(raw)) => {
        const want = new Set(ours.map((s) => s.toLowerCase()));
        const rows = md
          .split('\n')
          .filter((l) => l.startsWith('|') && want.has((backticked(cells(l)[0] ?? '')[0] ?? '').toLowerCase()))
          .map((l) => `| ${cells(l).join(' | ')} |`)
          .sort();
        if (rows.length === 0) throw new Error('none of our models are in the deprecations tables — the page was restructured');
        return `| Model | Release date | Shutdown date | Recommended replacement |\n${rows.join('\n')}\n`;
      },
    },
    {
      key: 'pages',
      index: true,
      url: 'https://aistudio.google.com/llms.txt',
      expect: 'text',
      extract: (md) =>
        [...md.matchAll(/aistudio\.google\.com\/docs\/([\w./-]*(?:image|imagen|video|veo|omni|banana|genie)[\w.-]*)\.md\b/g)]
          .map((m) => m[1])
          .filter((p) => !/understanding|robotics/.test(p)),
    },
  ],
  acknowledged: [
    {
      id: 'imagen-4.0-generate',
      reason: 'the models overview abbreviates the Imagen 4 family; the imagen source carries the real ids (imagen-4.0-*generate-001)',
    },
    // Two ids stay unacknowledged on purpose, as a weekly reminder (re-read 2026-12-23):
    // - gemini-omni-1.2-flash (video, priced): the Interactions API is its only surface, and its guide
    //   documents one call that blocks until the video is done ("Set `background=false` … for faster,
    //   synchronous unary generation"; Google's own sample script waits 600 s, 900+ for 4K). A blocking
    //   submit outlasts the router's 120 s attempt after Google has billed it. background-execution.md
    //   still names "standard Gemini models … and Managed Agents", not Omni. Add it when Omni runs with
    //   background=true: then it is a submit and a poll of GET /v1beta/interactions/{id}.
    // - genie-4 (world generation): a live WebRTC/WebSocket session a user steers, billed by the
    //   second it streams; no clip is returned. Skip or not is the user's call.
    { id: 'imagen-4.0-generate-001', reason: 'skipped 2026-09-11: Imagen 4 is deprecated and its announced shutdown (2026-08-17) has passed' },
    { id: 'imagen-4.0-ultra-generate-001', reason: 'skipped 2026-09-11: Imagen 4 is deprecated and its announced shutdown (2026-08-17) has passed' },
    { id: 'imagen-4.0-fast-generate-001', reason: 'skipped 2026-09-11: Imagen 4 is deprecated and its announced shutdown (2026-08-17) has passed' },
    // The Veo guide's "Model versions" still lists both; the deprecations table shuts them down 2026-06-30.
    // @see https://aistudio.google.com/docs/deprecations#veo-models (2026-12-23)
    { id: 'veo-3.0-generate-001', reason: 'skipped 2026-09-11: Google shut Veo 3.0 down 2026-06-30; its Veo 3.1 previews followed 2026-10-22 (leonardo/veo3.1 carries Veo 3.1)' },
    { id: 'veo-3.0-fast-generate-001', reason: 'skipped 2026-09-11: Google shut Veo 3.0 down 2026-06-30; its Veo 3.1 previews followed 2026-10-22 (leonardo/veo3.1 carries Veo 3.1)' },
  ],
};
