// BytePlus restructured its model list and pricing pages (2026-10): a
// `## <family>` section per medium, each split into `###` tables, an "Also
// supports `id`" second id, and "new" badges glued to bold names
// (ByteDance/MiniMax/Vidu audit D1–D4, 2026-10-30).
import { test } from 'node:test';
import assert from 'node:assert/strict';

import bytedance from '../providers/bytedance.mjs';

const page = (md) => ({ Result: { MDContent: md } });
const source = (key) => bytedance.sources.find((s) => s.key === key);
const ours = Object.values(bytedance.models).flat();

const MODEL_LIST = `## Text and code generation

|Model ID |Context |
|---|---|
|[seed-2-0-260128](https://x) |256k |

## Video generation

### Capabilities

|Model ID |Text\\-to\\-video |First\\-frame\\-to\\-video |
|---|---|---|
|[dreamina-seedance-2-0-mini-260615](https://x) |Yes |Yes |
|[seedance-1-0-pro-250528](https://x) |Yes |Yes |

### Limits

|Model ID |Max RPM |
|---|---|
|[seedance-1-0-pro-250528](https://x) |600 |

Retiring models

|Model ID |Recommended replacement |
|---|---|
|[seedance-1-5-pro-251215](https://x) |\`dreamina-seedance-2-0-mini-260615\` |

## Image generation

### Capabilities

|Model ID |Layer decomposition |
|---|---|
|[dola-seedream-5-0-flash-260915](https://x) |Yes |
|[seedream-5-0-260128](https://x)<br><br>Also supports \`seedream-5-0-lite-260128\` |No |

## 3D generation

|Model ID |Output |
|---|---|
|[hyper3d-gen2-260112](https://x) |glb |
`;

test("the model list is read from each medium's tables, second ids included", () => {
  const ids = source('model-list').extract(page(MODEL_LIST));
  assert.deepEqual(
    [...new Set(ids)].sort(),
    ['dola-seedream-5-0-flash-260915', 'dreamina-seedance-2-0-mini-260615', 'seedance-1-0-pro-250528', 'seedance-1-5-pro-251215', 'seedream-5-0-260128', 'seedream-5-0-lite-260128'],
  );
  const snap = source('model-list').snapshot(page(MODEL_LIST), '', { ours });
  assert.match(snap, /dreamina-seedance-2-0-mini-260615 \| Yes \| Yes/);
  assert.match(snap, /seedream-5-0-lite-260128/);
  assert.doesNotMatch(snap, /600/, 'rate limits are not typings');
});

const PRICING = `## Large language models

### Pricing

|Model |Input |
|---|---|
|seed\\-2\\-0\\-260128 |$1 |

## Video generation models

### Pricing

**Input without video**

|Model |Online inference |||Offline inference |
|---|---|---|---|---|
| |480p and 720p |1080p |4K | |
|dreamina\\-seedance\\-2\\-0\\-mini\\-260615 |$3.5 |Not supported |Not supported |Not supported |
|seedance\\-1\\-0\\-pro\\-250528 |$2.5 |||$1.25 |

### Billing examples

#### Seedance 1.0 Pro

|Resolution |Ratio |Price |
|---|---|---|
|1080p |16:9 |$0.61 |

## Image generation models

### Pricing

|Model ID |Input image |Output image |
|---|---|---|
|\`seedream-4-0-250828\` |Free |$0.03 |
|\`dola-seedream-5-0-flash-260915\` |Free |$0.018 |
|\`seededit-3-0-i2i-250628\` |Free |$0.03 |
`;

test("prices are read from each medium's own Pricing section", () => {
  const ids = source('pricing').extract(page(PRICING));
  assert.deepEqual([...ids].sort(), [
    'dola-seedream-5-0-flash-260915', 'dreamina-seedance-2-0-mini-260615', 'seedance-1-0-pro-250528', 'seededit-3-0-i2i-250628', 'seedream-4-0-250828',
  ]);
  const snap = source('pricing').snapshot(page(PRICING), '', { ours });
  assert.match(snap, /seedance-1-0-pro-250528 \| \$2\.5/);
  assert.match(snap, /\$0\.61/, 'the billing example our flat price comes from');
  assert.match(snap, /seedream-4-0-250828 \| Free \| \$0\.03/);
  // Seedream 5.0 Flash is carried since 2026-11-03; SeedEdit is not.
  assert.match(snap, /dola-seedream-5-0-flash-260915 \| Free \| \$0\.018/);
  assert.doesNotMatch(snap, /seed-2-0-260128|seededit/);
});

// Since 2026-12-27 a tier's range stands in the cell with a bare `<`, between
// real tags: "1536² × 1.05² < P ≤ 2048² …". Read as a tag, it took the price
// after it along, up to the next `>`, and nothing watched the 2K and 4K prices.
test('a bare < in a price cell is no tag', () => {
  const cell =
    '<br>921,600 ≤ P ≤ 1536² × 1.05² (2,601,123.84): $0.0200<br><br><div style="text-align: right"><br>1536² × 1.05² (2,601,123.84) < P ≤ 2048² × 1.05² (4,624,220.16): $0.0350</div><br><br>' +
    '<div style="text-align: right"><br>2048² × 1.05² (4,624,220.16) < P ≤ 2880² (8,294,400): $0.0790</div><br>';
  const md = PRICING.replace('|\`seedream-4-0-250828\` |Free |$0.03 |', `|\`dola-seedream-5-5-261028\` |<br>$0.008<br> |${cell} |`);
  assert.notEqual(md, PRICING);
  const snap = source('pricing').snapshot(page(md), '', { ours });
  assert.match(snap, /dola-seedream-5-5-261028 \| \$0\.008 \| 921,600 ≤ P ≤ [^|]*\$0\.0200 [^|]*< P ≤ 2048² [^|]*\$0\.0350 [^|]*< P ≤ 2880² [^|]*\$0\.0790 \|/);
  assert.doesNotMatch(snap, /<div|<br|text-align/, 'the real tags are gone');
});

test('a "new" badge glued to a bold name is not part of the name', () => {
  const md = '### Body parameters\n\n**layer_decompositionnew** `boolean` `Optional`\n\n**model** `string` `Required`\n';
  assert.deepEqual(source('video-api').extract(page(md)), ['layer_decomposition', 'model']);
});

// 2026-11-09: the image page renamed its request-body heading to "### Body
// parameters" (under "## Request parameters") and appends a " | Title" to
// each signature; the video page did the same on 2026-12-22.
const IMAGE_API = `## Request parameters

### Body parameters

**prompt** \`string\`  |  Prompt

**Image generation scenario ** **\`Required\`**

**model** \`string\` \`Required\`  |  Model ID

## Response parameters

**model** \`string\`  |  Model ID
`;

test('both API pages are read from their "### Body parameters" section', () => {
  assert.deepEqual(source('image-api').extract(page(IMAGE_API)), ['prompt', 'model']);
  const snap = source('image-api').snapshot(page(IMAGE_API), '', { ours });
  assert.equal(snap, 'prompt `string`\n  [Image generation scenario] Required\nmodel `string` `Required`\n');
  assert.deepEqual(source('video-api').extract(page(IMAGE_API)), ['prompt', 'model']);
  for (const key of ['image-api', 'video-api']) {
    assert.throws(() => source(key).extract(page(IMAGE_API.replace('### Body parameters', '### Request body'))), /"### Body parameters" not found/, key);
  }
});

// The video page's layout since 2026-12-22: unbolded object labels, a "Values
// for `role`" line per mode, reference counts in quoted bullets, a pixel table
// whose columns name the models after a caption, and "**Range**:" lines.
const VIDEO_API = `## Request parameters

### Body parameters

**model** \`string\` \`Required\`  |  Model ID

Image \`object\`

* > Quantity limit:

   * > Omni reference\\-to\\-video:

      * > Dreamina\\-Seedance\\-2.6 and Dreamina\\-Seedance\\-2.5: 30 images

      * > Dreamina\\-Seedance\\-2.0 series: 9 images

      * > Seedance\\-1.5\\-pro: 3 images

**role** \`string\`  |  Role/purpose

Image\\-to\\-video (reference images)

**Values for ** **\`role\`**: Required. Set \`role\` to \`reference_image\` for every reference image.

**ratio** \`string\` \`Default adaptive\`  |  Video aspect ratio

|Resolution |Aspect ratio |Width and height in pixels: Seedance\\-1.5 series |Width and height in pixels: Dreamina\\-Seedance\\-2.0 series |
|---|---|---|---|
|480p |\`16:9\` |854×480 |864×496 |

**seed** \`integer\` \`Default -1\`  |  Random seed

**Range**: \`[-1, 2147483647]\`

## Response parameters
`;

test("the video page's per-model pixels, reference counts, role values and ranges are kept, ours only", () => {
  const snap = source('video-api').snapshot(page(VIDEO_API), '', { ours: ['dreamina-seedance-2-0-mini-260615'] });
  assert.equal(
    snap,
    [
      'model `string` `Required`',
      'Image `object`',
      '  Dreamina-Seedance-2.0 series: 9 images',
      'role `string`',
      '  [Image-to-video (reference images)] role: Required. Set `role` to `reference_image` for every reference image.',
      'ratio `string` `Default adaptive`',
      '  | Resolution | Aspect ratio | Width and height in pixels: Dreamina-Seedance-2.0 series |',
      '  | 480p | `16:9` | 864×496 |',
      'seed `integer` `Default -1`',
      '  Range: `[-1, 2147483647]`',
      '',
    ].join('\n'),
  );
});
