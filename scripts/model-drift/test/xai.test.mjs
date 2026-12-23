// xAI's OpenAPI document takes any string for `model`, and its pages' .md twins
// show each model's lowest price only. The lineup and every price are in a
// script each docs page carries, one entry a model and region.
import { test } from 'node:test';
import assert from 'node:assert/strict';

import xai from '../providers/xai.mjs';

const source = (key) => xai.sources.find((s) => s.key === key);
const page = (clusterConfigs) =>
  `<!DOCTYPE html><html><body><script>globalThis.__XAI_PUBLIC_MODELS__=${JSON.stringify({ clusterConfigs })};</script><p>Models</p></body></html>`;

const IMAGE = {
  name: 'grok-imagine-image-2.0',
  inputModalities: ['TEXT', 'IMAGE'],
  resolutionPricing: [
    { resolution: 'IMAGE_RESOLUTION_1K', pricePerImage: '400000000', quality: 'low' },
    { resolution: 'IMAGE_RESOLUTION_1P5K', pricePerImage: '700000000', quality: 'medium' },
  ],
  pricePerInputImage: '100000000',
  supportedQualities: ['low', 'medium', 'auto'],
  defaultQuality: 'auto',
  rps: '6',
};
const VIDEO = {
  name: 'grok-imagine-video',
  aliases: ['grok-imagine-video-2026-01-28'],
  inputModalities: ['TEXT', 'IMAGE', 'VIDEO'],
  resolutionPricing: [{ resolution: 'VIDEO_RESOLUTION_480P', pricePerSecond: '500000000' }],
  pricePerInputImage: '20000000',
  pricePerInputVideoSecond: '100000000',
  rps: '10',
};

test('the models snapshot is each image and video model with its prices in dollars', () => {
  const east = { languageModels: [{ name: 'grok-4.7' }], imageGenerationModels: [IMAGE], videoGenerationModels: [VIDEO] };
  // Another region: the same models at other request rates, which aren't tracked.
  const west = { imageGenerationModels: [{ ...IMAGE, rps: '1' }], videoGenerationModels: [] };
  const html = page([east, west]);
  assert.deepEqual([...new Set(source('models').extract(html, html))], ['grok-imagine-image-2.0', 'grok-imagine-video']);
  assert.equal(
    source('models').snapshot(html, html),
    `grok-imagine-image-2.0
  reads TEXT, IMAGE
  1K low: $0.04 per image
  1.5K medium: $0.07 per image
  input image: $0.01
  quality: low, medium, auto (default auto)

grok-imagine-video
  also named grok-imagine-video-2026-01-28
  reads TEXT, IMAGE, VIDEO
  480P: $0.05 per second
  input image: $0.002
  input video second: $0.01
`,
  );
});

test('a price that differs by region shows both, and one of a new kind shows up', () => {
  const html = page([
    { videoGenerationModels: [VIDEO] },
    { videoGenerationModels: [{ ...VIDEO, pricePerInputImage: '40000000', pricePerInputAudioSecond: '10000000' }] },
  ]);
  const snapshot = source('models').snapshot(html, html);
  assert.equal(snapshot.match(/^grok-imagine-video$/gm).length, 2);
  assert.match(snapshot, /input image: \$0\.002\n/);
  assert.match(snapshot, /input image: \$0\.004\n[^]*input audio second: \$0\.001\n/);
});

test('a docs page without the model list fails its source instead of reading as no models', () => {
  for (const html of ['<!DOCTYPE html><html><body>Models</body></html>', page([]), page([{ languageModels: [{ name: 'grok-4.7' }] }])]) {
    assert.throws(() => source('models').extract(html, html), /model list|image or video/);
  }
});

test('the video table names each model and what it takes, without the page around it', () => {
  const md = `# Video overview

| Not | this one |
| --- | --- |
| a | b |

## Capabilities and specifications

| Capability | \`grok-imagine-video-1.5\` | \`grok-imagine-video-1.5-lite\` |
| --- | --- | --- |
| [Reference images](/developers/model-capabilities/video/reference-to-video) | Yes: Up to 14 images, 15 s, 720p | Not supported |

Prose after it.
`;
  assert.deepEqual(source('video-table').extract(md, md), ['grok-imagine-video-1.5', 'grok-imagine-video-1.5-lite']);
  assert.equal(
    source('video-table').snapshot(md, md),
    '| Capability | `grok-imagine-video-1.5` | `grok-imagine-video-1.5-lite` |\n| Reference images | Yes: Up to 14 images, 15 s, 720p | Not supported |\n',
  );
  assert.throws(() => source('video-table').extract('# Video overview', '# Video overview'), /Capabilities and specifications/);
});

test('the reference-to-video limits are its tables, less the ones that map SDK field names', () => {
  const md = `# Reference-to-video

| Limit | Value |
|-------|-------|
| Resolution | Up to **720p** on \`grok-imagine-video-1.5\` |

\`\`\`bash
echo "a" | b
| not | a table |
\`\`\`

| Field | REST | Python SDK |
|---|---|---|
| Image | \`image\` | \`image_url\` |

| Constraint | Detail |
|---|---|
| Count | At most 4 keyframes per request. |
`;
  assert.equal(
    source('video-limits').snapshot(md, md),
    '| Limit | Value |\n| Resolution | Up to **720p** on `grok-imagine-video-1.5` |\n\n| Constraint | Detail |\n| Count | At most 4 keyframes per request. |\n',
  );
});

test('the release notes keep the entries about Grok Imagine, with their month', () => {
  const md = `# Release notes

## November

### grok-build-0.1 end of life

\`grok-build-0.1\` is no longer served.

### grok-imagine-image-quality retired

Now served by \`grok-imagine-image-2.0-low\`. See the [migration guide](/developers/migration/x).

## August

### Grok 4.6

It has text and image inputs.
`;
  assert.deepEqual(source('release-notes').extract(md, md), ['November: grok-imagine-image-quality retired']);
  assert.equal(
    source('release-notes').snapshot(md, md),
    'November: grok-imagine-image-quality retired\nNow served by `grok-imagine-image-2.0-low`. See the migration guide.\n',
  );
});

test('every row is compared with the request schema of the call its adapter makes', () => {
  assert.equal(source('openapi').typings, true);
  assert.deepEqual(Object.keys(xai.typingsFrom).sort(), Object.keys(xai.models).sort());
  const spec = {
    paths: {
      '/v1/images/generations': { post: { requestBody: { content: { 'application/json': { schema: { $ref: '#/components/schemas/Generate' } } } } } },
      '/v1/images/edits': { post: { requestBody: { content: { 'application/json': { schema: { type: 'object' } } } } } },
      '/v1/images/{request_id}': { get: {} },
      '/v1/videos/generations': { post: { requestBody: { content: { 'application/json': { schema: { type: 'object' } } } } } },
      '/v1/videos/edits': { post: { requestBody: { content: { 'application/json': { schema: { type: 'object' } } } } } },
      '/v1/videos/extensions': { post: { requestBody: { content: { 'application/json': { schema: { type: 'object' } } } } } },
      '/v1/videos/upscales': { post: {} },
      '/v1/responses': { post: {} },
    },
    components: { schemas: { Generate: { type: 'object', properties: { resolution: { enum: ['1k', '2k'], description: 'The size.' } } } } },
  };
  const ids = source('openapi').extract(spec);
  assert.deepEqual(ids, [
    'POST /v1/images/generations', 'POST /v1/images/edits', 'GET /v1/images/{request_id}', 'POST /v1/videos/generations', 'POST /v1/videos/edits',
    'POST /v1/videos/extensions', 'POST /v1/videos/upscales',
  ]);
  const snapshot = source('openapi').snapshot(spec, '', { ours: Object.values(xai.models) });
  assert.match(snapshot, /^POST \/v1\/videos\/upscales$/m, 'a new media endpoint changes the snapshot');
  assert.match(snapshot, /"enum": \[\s*"1k",\s*"2k"\s*\]/);
  assert.doesNotMatch(snapshot, /The size/);
});

// One model edits and extends a clip, so the lineup says nothing about either:
// what a clip may be is in each guide's own table.
test("a clip row's limits are its guide's table of requirements", () => {
  assert.deepEqual(xai.typingsFrom['xai/grok-imagine-edit-video'], ['openapi', 'video-editing']);
  assert.deepEqual(xai.typingsFrom['xai/grok-imagine-extend-video'], ['openapi', 'video-extension']);
  const guide = ['# Video editing', '', '| Requirement | Value |', '|---|---|', '| Model | `grok-imagine-video` |', '| Source length | Up to **8.7 seconds** |', '', 'Prose about `grok-imagine-image`.', ''].join('\n');
  assert.deepEqual(source('video-editing').snapshot(guide), '| Requirement | Value |\n| Model | `grok-imagine-video` |\n| Source length | Up to **8.7 seconds** |\n');
  assert.throws(() => source('video-extension').snapshot('# Video extension\n\nUp to 15 seconds.\n'), /no requirements table/);
});
