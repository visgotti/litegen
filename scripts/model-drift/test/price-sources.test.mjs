// The price pages of vendors whose rows had none watched: a changed
// figure must change the snapshot, and a page without the tables must fail.
import { test } from 'node:test';
import assert from 'node:assert/strict';

import bedrock from '../providers/bedrock.mjs';
import minimax from '../providers/minimax.mjs';
import pixverse from '../providers/pixverse.mjs';
import vidu from '../providers/vidu.mjs';

const source = (definition, key) => definition.sources.find((s) => s.key === key) ?? assert.fail(`${definition.provider} has no "${key}" source`);
/** What the source makes of a page: the ids it names and its snapshot. */
const read = (definition, key, parsed) => {
  const s = source(definition, key);
  return { ids: [...new Set(s.extract(parsed, parsed))], snapshot: s.snapshot(parsed, parsed, { ours: [] }) };
};

const MINIMAX = `
## LLM

| Model | Price |
| :- | :- |
| MiniMax-M3 | \\$0.30 |

## Video

[Recharge Now](https://platform.minimax.io/user-center/payment/balance)

### H3 Series Flagship Models

<table>
  <thead>
    <tr>
      <th>Model</th>
      <th>Output Resolution</th>
      <th>Output Video\\
      per second</th>
    </tr>
  </thead>

  <tbody>
    <tr>
      <td rowSpan="2">**MiniMax-H3**\\
      Quality first, for high-quality video creation.</td>
      <td>2K</td>
      <td>\\$0.13</td>
    </tr>

    <tr>
      <td>768P</td>
      <td>\\$0.08</td>
    </tr>
  </tbody>
</table>

* **Image input**: The first **5 images** per task are free; additional images are billed per image.

> [accordion] View flagship model task types
>
> <table>
>   <tbody>
>     <tr>
>       <td>MiniMax-H3</td>
>       <td>Yes</td>
>     </tr>
>   </tbody>
> </table>

> [accordion] Legacy Models
>
> | Model | Price |
> | :- | :- |
> | T2V-01 / T2V-01-Director | \\$0.43 per 720P, 6s video |

## Image

> [accordion] Legacy Models
>
> | Model | Price |
> | :- | :- |
> | image-01 image-01-live | \\$0.0035 per image |

## Audio

| speech-3 | \\$60 |
`;

test("MiniMax's price snapshot is its video and image tables, each row with the model it belongs to", () => {
  const { ids, snapshot } = read(minimax, 'pricing', MINIMAX);
  assert.deepEqual(ids, ['MiniMax-H3', 'T2V-01', 'T2V-01-Director', 'image-01', 'image-01-live']);
  assert.equal(
    snapshot,
    [
      '## Video',
      '### H3 Series Flagship Models',
      '| Model | Output Resolution | Output Video per second |',
      '| MiniMax-H3 Quality first, for high-quality video creation. | 2K | $0.13 |',
      '| MiniMax-H3 Quality first, for high-quality video creation. | 768P | $0.08 |',
      '* Image input: The first 5 images per task are free; additional images are billed per image.',
      '| T2V-01 / T2V-01-Director | $0.43 per 720P, 6s video |',
      '## Image',
      '| image-01 image-01-live | $0.0035 per image |',
      '',
    ].join('\n'),
  );
  assert.throws(() => read(minimax, 'pricing', '# Pricing\n\nSee our new page.\n'), /restructured/);
});

const VIDU = `
# Pricing

## **Credit Unit Price**

| Credits | Price（USD） |
| --- | --- |
| 1 | 0.005 |

## **Credit Consumption Details**

### ViduQ3

> **Note**
>
> For the viduq3-pro and viduq3-turbo models, off-peak pricing is only supported when the audio parameter is true.

| Capability | Model Version | Duration | Resolution | Credit Consumption |
| --- | --- | --- | --- | --- |
| - Image-to-video | viduq3-pro | 1-16 seconds | 1080p | 24 credits/second |
| - Reference-to-video | viduq3 | 3-16 | 540p | 7 credits/second |

### **ViduQ2**

For detailed pricing information, see: [Q2 Pricing Information](https://vendor.test/q2)

**The direct audio/video output feature consumes an additional 15 credits on top of the corresponding task.**

| **Capability** | **Model** | **Resolution** | **Pricing** |
| --- | --- | --- | --- |
| Text-to-video | Q2 | 540P | 10 credits for the 1st second, +2 credits/second thereafter |

### Vidu S2 Real-time Digital Human

| Model | Avatar Real-time Edition |
| --- | --- |
| Duration Fee | 1.5 credits/second |

### **Image Generation Capability**

| Capability | Model | Resolution | Credit Consumption |
| --- | --- | --- | --- |
| Text-to-image | viduq2 | 1080p | 6 |
`;

test("Vidu's price snapshot is a credit's price and the tables of what is carried, with the sentences that add credits", () => {
  const { ids, snapshot } = read(vidu, 'pricing', VIDU);
  assert.deepEqual(ids, ['viduq3-pro', 'viduq3', 'Q2', 'viduq2']);
  assert.equal(
    snapshot,
    [
      '## Credit Unit Price',
      '| Credits | Price（USD） |',
      '| 1 | 0.005 |',
      '### ViduQ3',
      'For the viduq3-pro and viduq3-turbo models, off-peak pricing is only supported when the audio parameter is true.',
      '| Capability | Model Version | Duration | Resolution | Credit Consumption |',
      '| - Image-to-video | viduq3-pro | 1-16 seconds | 1080p | 24 credits/second |',
      '| - Reference-to-video | viduq3 | 3-16 | 540p | 7 credits/second |',
      '### ViduQ2',
      'For detailed pricing information, see: Q2 Pricing Information',
      'The direct audio/video output feature consumes an additional 15 credits on top of the corresponding task.',
      '| Capability | Model | Resolution | Pricing |',
      '| Text-to-video | Q2 | 540P | 10 credits for the 1st second, +2 credits/second thereafter |',
      '### Image Generation Capability',
      '| Capability | Model | Resolution | Credit Consumption |',
      '| Text-to-image | viduq2 | 1080p | 6 |',
      '',
    ].join('\n'),
  );
  assert.throws(() => read(vidu, 'pricing', '# Pricing\n\nSee our new page.\n'), /restructured/);
});

const PIXVERSE = `
# PixVerse API Pricing

## Billing Overview

| Item | Rule |
| --- | --- |
| USD reference | 225 Credits = USD 1; 1 Credit ≈ USD 0.004444. |
| Creation response | \`Resp.credits\` is the request-level Credit value. |

### How to Read the Tables

- **Not listed:** no public rate is provided.

## PixVerse V7

V7 uses the same rate with or without output audio.

### V7 rates

| Output resolution | Per second | 5 seconds |
| --- | :---: | :---: |
| 480p | **8**<br><span style="color:#687386;font-size:0.88em">US$0.036</span> | **40**<br><span style="color:#687386">US$0.178</span> |

### V7 billing examples

| Mode | Input | Calculation |
| --- | --- | --- |
| Text-to-video | Text | 10 × 16 |

## Core Capabilities

### C1, V6, V6 Max, and V6 Video References

Billed per generated second. See [Extend](https://vendor.test/extend).

| Model | Audio | 360p | 1080p |
| --- | --- | --- | --- |
| V6 | Off | **5 Credits/s**<br>US$0.022/s | **18 Credits/s**<br>US$0.080/s |
| V6 Max | On | **9 Credits/s**<br>US$0.040/s | **28 Credits/s**<br>US$0.124/s

### V5.5

Fixed Credits per request.

#### Multi-shot

| Duration | Audio | 360p |
| --- | --- | --- |
| 5 seconds | Off | **75 Credits**<br>US$0.333 |

Legacy-model availability depends on the active endpoint and your account.

## Solutions

### Avatar

| 360p |
| --- |
| **5 Credits/unit**<br>US$0.022/unit |

## Special Pricing

### Multi-Transition

Fixed duration tiers for \`motion_mode=normal\`. The \`fast\` mode doubles the Credit amount.

| Duration | 360p / 540p |
| --- | --- |
| 1 second | **23 Credits**<br>US$0.102 |

### Video and Effect Templates

Template prices vary.

## Calculation Examples

| Configuration | Credits |
| --- | --- |
| C1, 1080p, audio off, 5 seconds | 19 x 5 = 95 Credits |
`;

test("PixVerse's price snapshot is a credit's price and the tables of what is carried", () => {
  const { ids, snapshot } = read(pixverse, 'pricing', PIXVERSE);
  assert.deepEqual(ids, ['PixVerse V7', 'V7 rates', 'C1, V6, V6 Max, and V6 Video References', 'V5.5', 'Multi-Transition']);
  assert.equal(
    snapshot,
    [
      '| USD reference | 225 Credits = USD 1; 1 Credit ≈ USD 0.004444. |',
      '## PixVerse V7',
      'V7 uses the same rate with or without output audio.',
      '### V7 rates',
      '| Output resolution | Per second | 5 seconds |',
      '| 480p | 8 US$0.036 | 40 US$0.178 |',
      '### C1, V6, V6 Max, and V6 Video References',
      'Billed per generated second. See Extend.',
      '| Model | Audio | 360p | 1080p |',
      '| V6 | Off | 5 Credits/s US$0.022/s | 18 Credits/s US$0.080/s |',
      '| V6 Max | On | 9 Credits/s US$0.040/s | 28 Credits/s US$0.124/s',
      '### V5.5',
      'Fixed Credits per request.',
      '#### Multi-shot',
      '| Duration | Audio | 360p |',
      '| 5 seconds | Off | 75 Credits US$0.333 |',
      'Legacy-model availability depends on the active endpoint and your account.',
      '### Multi-Transition',
      'Fixed duration tiers for `motion_mode=normal`. The `fast` mode doubles the Credit amount.',
      '| Duration | 360p / 540p |',
      '| 1 second | 23 Credits US$0.102 |',
      '',
    ].join('\n'),
  );
  for (const page of ['# Pricing\n\nSee our new page.\n', PIXVERSE.replace('USD reference', 'Reference'), PIXVERSE.replaceAll(/^#+ (?=PixVerse V|V7|C1|V5|Multi)/gm, '## The ')]) {
    assert.throws(() => read(pixverse, 'pricing', page), /restructured/);
  }
});

test("Bedrock's price snapshot names each model's rate, read from AWS's price map by its code", () => {
  const map = (rates) => ({ regions: { 'US West (Oregon)': rates, 'US East (N. Virginia)': {} } });
  const every = new Proxy({}, { get: (_, code) => (typeof code === 'string' ? { price: '0.1400000000' } : undefined) });
  const { ids, snapshot } = read(bedrock, 'prices', map(every));
  assert.deepEqual(ids.sort(), Object.values(bedrock.models).sort(), 'every carried model has a rate');
  assert.equal(
    snapshot,
    [
      'Stable Diffusion 3.5 Large, an image: $0.14',
      'Stable Image Core, an image: $0.14',
      'Stable Image Ultra, an image: $0.14',
      'Luma Ray2 720p 24 fps, a second: $0.14',
      'Luma Ray2 540p 24 fps, a second: $0.14',
      '',
    ].join('\n'),
  );
  assert.throws(() => read(bedrock, 'prices', map({})), /no rate .* for Stable Diffusion 3\.5 Large/);
});
