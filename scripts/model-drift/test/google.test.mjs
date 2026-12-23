// Google's docs moved to aistudio.google.com/docs (seen 2026-12-23): `<page>.md`
// is markdown whose tables are HTML with markdown cells, whose headings end in
// `{#id}`, and whose tabs are a bare label line above the block they title.
import { test } from 'node:test';
import assert from 'node:assert/strict';

import google, { markdown } from '../providers/google.mjs';

const source = (key) => google.sources.find((s) => s.key === key);
const ours = Object.values(google.models).flat();
const row = (tag, cells) => `<tr>\n${cells.map((c) => (c ? `<${tag}>\n\n${c}\n\n</${tag}>` : `<${tag}></${tag}>`)).join('\n')}\n</tr>`;
/** A table as Google serves it: the first body row is `<th>` too, an empty cell is one line. */
const table = (head, [first, ...rest]) =>
  `<table>\n<thead>\n${row('th', head)}\n</thead>\n<tbody>\n${[row('th', first), ...rest.map((r) => row('td', r))].join('\n')}\n</tbody>\n</table>`;

const MODELS = `# Models

## Gemini 4 {#gemini-4}

${table(['Model', 'Endpoint'], [['[Gemini Carbon](/docs/models/gemini-4-carbon)', '`gemini-4-carbon`']])}

## Generative media models {#generative-media-models}

*This section contains all generative media models*

${table(['Model', 'Description', 'Endpoint'], [
  ['[Nano Banana 3](/docs/models/gemini-nano-banana-3)', 'Image generation and editing\nacross 1K and 8K.', '`gemini-nano-banana-3`'],
  ['[Genie 4](/docs/models/genie-4)', 'Real-time interactive worlds.', '`genie-4`'],
  ['[Two ids](/docs/models/x)', 'A cell may hold several.', '`gemini-a-image`   \n`gemini-b-image`'],
  ['Imagen 4 (Shut down)', 'Text-to-image model.', '`imagen-4.0-generate`'],
])}

## Music generation models {#music-models}

${table(['Model', 'Description', 'Endpoint'], [['[Lyria 4](/docs/models/lyria-4)', 'Songs.', '`lyria-4`']])}
`;

test('the media section is the scope: every endpoint in it, a new family included, and nothing shut down', () => {
  assert.deepEqual(source('models').extract(MODELS), ['gemini-nano-banana-3', 'genie-4', 'gemini-a-image', 'gemini-b-image']);
  assert.throws(() => source('models').extract('# Models\n\n## Gemini 4 {#gemini-4}\n'), /Generative media models.*restructured/);
});

const IMAGES = `# Nano Banana image generation

## Model selection {#model-selection}

* **Nano Banana 3**: The
  [Gemini Nano Banana 3](/docs/models/gemini-nano-banana-3) model
  (\`gemini-nano-banana-3\`). The latest model.

* **Nano Banana**: The [Gemini 2.5 Flash Image](/docs/models/gemini-2.5-flash-image) model
  (\`gemini-2.5-flash-image\`). The legacy model.

### Native alpha transparency {#native-alpha-transparency}

| \`imageConfig.background\` | Behavior |
| :--- | :--- |
| \`"TRANSPARENT"\` | Forces a transparent RGBA PNG background |

#### Generate a transparent RGBA asset {#generate-transparent-asset}

Python

\`\`\`python
image_config={"python_only": 1}
\`\`\`

REST

\`\`\`bash
curl -d '{
  "generationConfig": {"imageConfig": {"background": "TRANSPARENT"}}
}'
# Save the image
jq -r '.candidates[0]' resp.json > a.png
\`\`\`

#### Direct upsampling rules and billing {#direct-upsampling-rules}

* **Image-only input:** Pass 1 to 14 images. Including user text returns a
  \`400 INVALID_ARGUMENT\` error.

### Hard mask-based editing {#hard-mask-editing}

REST

\`\`\`bash
# 1. Encode both images
jq -n --rawfile base base.b64 '{
  contents: [{parts: [
    {inlineData: {mimeType: "image/png", data: $base}, imageMetadata: {referenceType: "BASE_IMAGE"}},
    {text: "Layers: (1) the background, prose: not a key"}
  ]}]
}' > req.json
\`\`\`

**Hard mask requirements:**

* **Mask polarity:** White pixels (\`> 127\`) are editable; black pixels
  (\`<= 127\`) remain preserved.
* **Base image resolution limits:** \`BASE_IMAGE\` must fall between \`512x512\`
  and the \`2K\` patch budget.

### Use up to 14 reference images {#use-14-images}

| Gemini Nano Banana 3 | Gemini 3 Pro Image |
| :--- | :--- |
| Up to 10 images of objects | Up to 6 images of objects |

### Aspect ratios and image size {#aspect-ratios-and-image-size}

The sizes are listed in the following tables:

Nano Banana 3

| Aspect ratio | 1K resolution |
| :--- | :--- |
| **1:1** | 1024x1024 |

Gemini 2.5 Flash Image

| Aspect ratio | Resolution |
| --- | --- |
| 1:1 | 1024x1024 |

## When to use Imagen {#choose-a-model}
`;

test('the image guide yields its models, tables under their tab names, upscale and mask rules, and REST request keys', () => {
  const src = source('image-generation');
  assert.deepEqual([...new Set([...IMAGES.matchAll(src.extract)].map((m) => m[0]))].sort(), ['gemini-2.5-flash-image', 'gemini-nano-banana-3']);
  const snap = src.snapshot(IMAGES, '', { ours });
  assert.match(snap, /^gemini-nano-banana-3 — Nano Banana 3 \/ Gemini Nano Banana 3\ngemini-2\.5-flash-image — Nano Banana \/ Gemini 2\.5 Flash Image$/m);
  assert.match(snap, /#### Nano Banana 3\n\| Aspect ratio \| 1K resolution \|\n[^\n]*\n\| \*\*1:1\*\* \| 1024x1024 \|\n\n#### Gemini 2\.5 Flash Image\n/, 'a tab names its table');
  assert.match(snap, /`"TRANSPARENT"` \| Forces a transparent/);
  assert.match(snap, /# upscale rules\n\* \*\*Image-only input:\*\* Pass 1 to 14 images\. Including user text returns a `400 INVALID_ARGUMENT` error\.\n/);
  assert.match(snap, /Mask polarity:\*\* White pixels \(`> 127`\) are editable; black pixels \(`<= 127`\) remain preserved\./, 'a bullet is one line, however it wraps');
  const keys = snap.split('# request keys in the REST samples\n')[1].trim().split('\n');
  assert.deepEqual(keys, ['background', 'contents', 'data', 'generationConfig', 'imageConfig', 'imageMetadata', 'inlineData', 'mimeType', 'parts', 'referenceType', 'text'], 'quoted JSON and jq keys, from REST samples only');
});

test("a sample's # comment is not a heading, and a heading loses its {#id}", () => {
  const md = markdown(IMAGES);
  assert.ok(!/^# (Save|1\.)/m.test(md), md);
  assert.match(md, /^## Model selection$/m);
  assert.match(md, /^#### REST$/m);
});

const property = (code) => table(['Property', 'Description'], [['Model code', `**Gemini API**\n${code}`], ['Limits', '**Text input**\n1,024 tokens']]);

test('a model card names its codes, and a Veo model the page says was shut down is not listed', () => {
  assert.deepEqual(source('imagen').extract(`# Imagen 4\n\n## x {#x}\n\n${property('`imagen-4.0-generate-001`\n\n`imagen-4.0-fast-generate-001`')}`), ['imagen-4.0-generate-001', 'imagen-4.0-fast-generate-001']);
  const veo = `> **Warning:**
>
> Veo 3.1 Preview (\`veo-3.1-generate-preview\`) in the
> Gemini API was [shut down](/docs/deprecations) on **October 22, 2026**. Migrate to \`gemini-omni-1.2-flash\`.

## Veo API parameters and specifications {#veo-model-parameters}

| Parameter | Veo 3.1 |
| :--- | :--- |
| \`prompt\`: The text description. | \`string\` |

REST

\`\`\`bash
curl -d '{"instances": [{"prompt": "x"}]}'
\`\`\`

## Model versions {#model-versions}

Veo 3.1 Preview (Deprecated)

${property('`veo-3.1-generate-preview`')}

Veo 3 (Deprecated)

${property('`veo-3.0-generate-001`')}
`;
  assert.deepEqual(source('veo').extract(veo), ['veo-3.0-generate-001']);
  const snap = source('veo').snapshot(veo, '', { ours });
  assert.match(snap, /\| prompt \| `string` \|/, 'the first column is cut to the parameter');
  assert.match(snap, /#### Veo 3 \(Deprecated\)\n\| Property \| Description \|/);
});

test('the lifecycle snapshot is our models rows, and a page with none of them is broken', () => {
  const page = `## Nano Banana models {#nano-banana-models}

${table(['Model', 'Release date', 'Shutdown date', 'Recommended replacement'], [
  ['`gemini-nano-banana-3`', 'December 8, 2026', 'No shutdown date announced', ''],
  ['`gemini-2.5-flash-image`', 'October 2, 2025', 'March 15, 2027', '`gemini-3.1-flash-lite-image`'],
  ['`gemini-3-pro-image-preview`', 'November 20, 2025', 'June 25, 2026', '`gemini-3-pro-image`'],
  ['`gemini-embedding-2`', 'April 22, 2026', 'No shutdown date announced', ''],
])}
`;
  assert.deepEqual(source('lifecycle').extract(page), ['gemini-nano-banana-3', 'gemini-2.5-flash-image', 'gemini-3-pro-image-preview']);
  assert.equal(source('lifecycle').snapshot(page, '', { ours }), [
    '| Model | Release date | Shutdown date | Recommended replacement |',
    '| `gemini-2.5-flash-image` | October 2, 2025 | March 15, 2027 | `gemini-3.1-flash-lite-image` |',
    '| `gemini-nano-banana-3` | December 8, 2026 | No shutdown date announced |  |',
    '',
  ].join('\n'));
  assert.throws(() => source('lifecycle').snapshot('# Gemini deprecations\n', '', { ours }), /restructured/);
});

test('the docs index is read for its image, video and world pages', () => {
  const index = `- [Nano Banana 3](https://aistudio.google.com/docs/models/gemini-nano-banana-3.md): x
- [Genie 4](https://aistudio.google.com/docs/genie.md): x
- [Omni](https://aistudio.google.com/docs/omni.md): x
- [Video understanding](https://aistudio.google.com/docs/video-understanding.md): x
- [Pricing](https://aistudio.google.com/docs/pricing.md): x`;
  assert.deepEqual(source('pages').extract(index), ['models/gemini-nano-banana-3', 'genie', 'omni']);
});
