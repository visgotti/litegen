// Tripo (VAST AI) — the v3 API docs, every page served as a markdown twin
// (`<page>.md`). Carried: the rig (POST /animations/rig, after the free
// POST /animations/rig-check), the retarget (POST /animations/retarget), the
// generation models (POST /generation/{text,image,multiview}-to-model) and the
// texture models (POST /models/texture).
// The rig's vendor ids are the rig `model` versions the adapter sends —
// mapping mirrors litegen-core/src/providers/model3d/tripo.rs `rig_model`:
// v3.0 for humanoids and `others`, v2.5 for creatures — read only from the
// code-formatted values opening the `### model` section's list items. The
// generation and texture models' are the `model` versions in the same file's
// `GENERATORS` and `TEXTURERS`, read the same way. The retarget's are the
// preset ids the catalog row offers, read from the
// `### animation` section's bullets for v2.5/v3.0 rigs (the v1.0 rig's
// `preset:biped:*` list is acknowledged). Image-to-multiview
// (POST /generation/image-to-multiview, the image adapter
// litegen-core/src/providers/image/tripo.rs) has no model versions: its
// vendor id is the endpoint's name, and its snapshot the request field and the
// view URLs the result names. The price page's markdown twin holds its tables;
// the lines of the operations and models carried are snapshotted, in USD since
// 2026-12-01 ("Tripo API will switch to displaying feature prices and account
// balances in USD", en/docs/billing).

const DOCS = 'https://developers.tripo3d.ai/en/docs';
const VERSION = /^(?:S-)?v\d+\.\d+-\d{8}$|^P\d+-\d{8}$/;

/** A page's `### <name>` section, up to the next heading of any level. */
function section(md, name) {
  const part = md.split(/^(?=#{1,6} )/m).find((s) => s.startsWith(`### ${name}\n`));
  if (!part) throw new Error(`page has no "### ${name}" section`);
  return part;
}

/** The code-formatted values opening a section's `- ` list items. */
const listed = (s) => [...s.matchAll(/^- `([^`]+)`/gm)].map((m) => m[1]);

/** One line per parameter: its name and the values it lists (prose dropped). */
const params = (md, names) => names.map((n) => `${n}: ${listed(section(md, n)).join(', ')}`).join('\n') + '\n';

/**
 * One line per request field of an endpoint page (every `### ` section before
 * its examples): the field, its type and default, and the values it lists.
 * A face limit depends on the model, so its table rows and per-model bullets
 * follow as they are.
 */
function requestFields(md) {
  const request = md.split(/^## (?:Request|Response) Example/m)[0].split(/^## Request Parameters$/m)[1];
  if (!request) throw new Error('page has no "## Request Parameters" section');
  const lines = request.split(/^(?=### )/m).filter((s) => s.startsWith('### ')).map((s) => {
    const name = s.match(/^### (\S+)/)[1];
    const type = s.match(/^- \*\*Type:\*\* (.+)$/m)?.[1].trim();
    if (!type) return null; // a `###` that groups fields, not a field
    const fallback = s.match(/^- \*\*Default:\*\* (.+)$/m)?.[1].trim();
    const field = `${name}: ${type}${fallback ? `, default ${fallback}` : ''}`;
    if (name === 'face_limit') {
      const limits = s.split('\n').filter((l) => /^\| (?!-|Mode)/.test(l) || /^- `P\d/.test(l));
      if (!limits.length) throw new Error('face_limit states no limit');
      return [field, ...limits.map((l) => `  ${l.replace(/\*\*/g, '')}`)].join('\n');
    }
    const values = listed(s).filter((v) => name !== 'model' || VERSION.test(v)).join(', ');
    return `${field}${values ? ` — ${values}` : ''}`;
  });
  const fields = lines.filter(Boolean);
  if (!fields.length) throw new Error('page documents no request fields');
  return fields.join('\n') + '\n';
}

/** An endpoint page of model versions: the ids its `### model` lists. */
const versionsPage = (key, page) => ({
  key,
  url: `${DOCS}/${page}.md`,
  expect: 'text',
  extract: (md) => listed(section(md, 'model')).filter((id) => VERSION.test(id)),
  snapshot: requestFields,
});

/** The price page's table rows that price what is carried, their links dropped. */
const PRICED = /^\| (?:(?:Text|Image|Multiview) to 3D|Texture \(|Rig Check|Auto Rig|Animation Retarget|Image to Multiview)/;
function priceLines(md) {
  const rows = md.split('\n').filter((l) => PRICED.test(l)).map((l) => l.replace(/ \| \[API Docs\]\([^)]*\) \|$/, ' |').trim());
  for (const name of ['Rig Check', 'Auto Rig', 'Animation Retarget', 'Image to Multiview', 'Texture (Standard)', 'Text to 3D', 'Image to 3D', 'Multiview to 3D']) {
    const row = rows.find((l) => l.startsWith(`| ${name} |`));
    if (!row) throw new Error(`price page has no "${name}" row`);
    if (!/\$\d|Free/.test(row)) throw new Error(`price page's "${name}" row has no price: ${row}`);
  }
  // The add-ons stacked on a generation (`-   HD Texture +$0.10`), and what
  // the page says of them per model.
  const addOns = md.split('\n').filter((l) => /^-\s+.+\+\$\d/.test(l)).map((l) => l.replace(/^-\s+/, '+ '));
  const notes = md.split('\n').filter((l) => /^(?:The add-ons below|P1 does not support)/.test(l));
  return [...rows, ...addOns, ...notes];
}

export default {
  provider: 'tripo',
  models: {
    'tripo/rig': ['v3.0-20260909', 'v2.5-20260210'],
    'tripo/animate': [
      'preset:idle', 'preset:walk', 'preset:run', 'preset:dive', 'preset:climb', 'preset:jump',
      'preset:slash', 'preset:shoot', 'preset:hurt', 'preset:fall', 'preset:turn',
      'preset:quadruped:walk', 'preset:hexapod:walk', 'preset:octopod:walk',
      'preset:serpentine:march', 'preset:aquatic:march',
    ],
    'tripo/multiview': 'image-to-multiview',
    // model3d/tripo.rs `GENERATORS`: one version per row, on every arm.
    'tripo/h3.5': 'v3.5-20261108',
    'tripo/h3.1': 'v3.1-20260211',
    'tripo/p2': 'P2-20260801',
    'tripo/p1': 'P1-20260311',
    // model3d/tripo.rs `TEXTURERS`.
    'tripo/texture': 'v3.5-20260815',
    'tripo/texture-s1': 'S-v1.0-20261209',
  },
  sources: [
    {
      key: 'rig',
      url: `${DOCS}/animations-rig.md`,
      expect: 'text',
      extract: (md) => listed(section(md, 'model')).filter((id) => VERSION.test(id)),
      snapshot: (md) => params(md, ['model', 'rig_type', 'spec', 'out_format']),
    },
    {
      key: 'retarget',
      url: `${DOCS}/animations-retarget.md`,
      expect: 'text',
      // Every code-formatted preset id in the `### animation` section: the
      // v2.5/v3.0 bullets and the v1.0 run-on list.
      extract: (md) => [...section(md, 'animation').matchAll(/`(preset:[\w:.-]+)`/g)].map((m) => m[1]),
      snapshot: (md) => {
        const animation = section(md, 'animation');
        const v3 = [...animation.matchAll(/^- [^:\n]+: (.+)$/gm)].map((m) => m[1].trim()).join('\n');
        return `presets (v2.5/v3.0):\n${v3}\n` + params(md, ['out_format']) + `animate_in_place: ${/### animate_in_place/.test(md)}\n`;
      },
    },
    {
      key: 'rig-check',
      url: `${DOCS}/animations-rig-check.md`,
      expect: 'text',
      index: true,
      extract: (md) => [...md.matchAll(/^### (\w+)$/gm)].map((m) => m[1]),
      snapshot: (md) => {
        const fields = [...md.matchAll(/^### (\w+)$/gm)].map((m) => m[1]);
        if (!fields.includes('riggable')) throw new Error('rig-check page no longer documents `riggable`');
        return `fields: ${fields.join(', ')}\nrig_type: ${listed(section(md, 'rig_type')).join(', ')}\n`;
      },
    },
    {
      key: 'image-to-multiview',
      url: `${DOCS}/generation-image-to-multiview.md`,
      expect: 'text',
      extract: (md) => [...md.matchAll(/^\*\*Endpoint:\*\* `POST \/generation\/([\w-]+)`/gm)].map((m) => m[1]),
      snapshot: (md) => {
        // Request and response fields: the `###` headings before the examples.
        const fields = [...md.split(/^## Request Example/m)[0].matchAll(/^### (\S+)$/gm)].map((m) => m[1]);
        const views = [...new Set([...md.matchAll(/\b(\w+_view_url)\b/g)].map((m) => m[1]))];
        if (!views.length) throw new Error('multiview page names no *_view_url');
        const endpoints = [...md.matchAll(/^\*\*Endpoint:\*\* `POST \/generation\/([\w-]+)`/gm)].map((m) => m[1]);
        return `endpoint: ${endpoints.join(', ')}\nfields: ${fields.join(', ')}\nviews: ${views.join(', ')}\n`;
      },
    },
    versionsPage('text-to-model', 'generation-text-to-model/standard'),
    versionsPage('image-to-model', 'generation-image-to-model/standard'),
    versionsPage('multiview-to-model', 'generation-multiview-to-model/standard'),
    versionsPage('text-to-model-p', 'generation-text-to-model/p'),
    versionsPage('image-to-model-p', 'generation-image-to-model/p'),
    versionsPage('multiview-to-model-p', 'generation-multiview-to-model/p'),
    versionsPage('texture', 'models-texture'),
    {
      key: 'pricing',
      prices: true,
      url: 'https://developers.tripo3d.ai/en/pricing.md',
      expect: 'text',
      index: true,
      extract: (md) => priceLines(md).filter((l) => l.startsWith('| ')).map((l) => l.split(' | ')[0].slice(2)),
      snapshot: (md) => priceLines(md).join('\n') + '\n',
    },
  ],
  acknowledged: [
    { pattern: /^preset:biped:/, reason: 'skipped 2026-10-30: the v1.0 rig model\'s 90+ biped presets; tripo/rig makes v2.5/v3.0 rigs, which take the preset: ids carried' },
    { id: 'v1.0-20240301', reason: 'skipped 2026-10-30: biped-only legacy rig model (Tripo\'s default); v3.0-20260909 is "recommended for humanoid characters" and takes every spec' },
    { id: 'v3.0-20250812', reason: 'skipped 2026-12-23: H3.0, "previous stable version" (tripo/h3.5 and tripo/h3.1 are carried); as a texture version it is "accepted, and run as `v3.5-20260815`"' },
  ],
  untyped: {},
};
