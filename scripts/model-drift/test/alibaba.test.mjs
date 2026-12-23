// Model Studio's pages are MDX: prices in JSX tables whose cells span rows, one
// tab a region, and a request's fields as prose around `<strong>name</strong>`.
import { test } from 'node:test';
import assert from 'node:assert/strict';

import alibaba from '../providers/alibaba.mjs';

const source = (key) => alibaba.sources.find((s) => s.key === key);
const cell = (text, rows = 1) => `<td rowSpan={${rows}} style={{ verticalAlign: "top" }}><p>${text}</p></td>`;
const head = (...titles) => `<thead><tr>${titles.map((t) => `<th><p><strong>${t}</strong></p></th>`).join('')}</tr></thead>`;

test("the price snapshot is Singapore's: each price beside its model and tier, the free quota left out", () => {
  const table = (price) =>
    `<table>${head('Model ID', 'Scope', 'Output image resolution', 'Unit price', 'Free quota<a href="/x">(Note)</a>')}<tbody>` +
    `<tr>${cell('vidu/vidu-image\\_reference2image', 2)}${cell('International', 2)}${cell('1K')}${cell(`\\$${price}/image`)}${cell('None', 2)}</tr>` +
    `<tr>${cell('2K')}${cell('\\$0.16/image')}</tr></tbody></table>`;
  const md = [
    '## Text Generation - Qwen',
    '### Qwen <span id="q" />',
    `<Tabs>\n  <Tab title="Singapore">\n${table('9')}\n  </Tab>\n</Tabs>`,
    '## Image Generation <span id="image" />',
    '### Vidu-Image Generation <span id="vidu" />',
    `<Tabs>\n  <Tab title="Singapore">\n${table('0.1')}\n${table('0.1')}\n  </Tab>\n  <Tab title="China (Beijing)">\n${table('0.09')}\n  </Tab>\n</Tabs>`,
  ].join('\n\n');
  const rows = ['  vidu/vidu-image_reference2image | International | 1K | $0.1/image', '  vidu/vidu-image_reference2image | International | 2K | $0.16/image'];
  assert.equal(source('prices').snapshot(md, md), ['Image Generation: Vidu-Image Generation', ...rows, ...rows].join('\n') + '\n');
  assert.deepEqual([...new Set(source('prices').extract(md, md))], ['vidu/vidu-image_reference2image']);
});

/** An API page: the OpenAI-compatible call's body, then the one the adapter makes. */
const apiPage = (body) => `
## OpenAI-compatible
        #### Request Body <span id="a" />
        <strong>model</strong> \`string\` <strong>(Required)</strong>

        Valid values: \`wan9.9-openai\`.

        ### Response parameters <span id="b" />
## HTTP
        ##### Request body (Request Body) <span id="c" />
${body}
        #### Response parameters <span id="d" />
        <strong>video_url</strong> \`string\`
`;

test("a request body is the adapter's own call: its fields, values and limits, without samples or prose", () => {
  const md = apiPage(`
        <strong>model</strong> \`string\` <strong>(Required)</strong>

        Model name. Example values: wan3.0-video, happywan.

        <strong>input</strong> \`object\` <strong>(Required)</strong>

        <Accordion title="Properties">
          <strong>prompt</strong> \`string\` (Optional)

          Describes the video.

          No more than 20,000 characters. See the [prompt guide](/help/guide-2).

          Example value: 1 cat.
        </Accordion>
        \`\`\`bash
        curl -d '{ "duration": 5 }'
        \`\`\`
        <table><tbody><tr>${cell('720P', 2)}${cell('16:9')}${cell('1280\\*720')}</tr><tr>${cell('9:16')}${cell('720\\*1280')}</tr></tbody></table>`);
  assert.deepEqual(source('wan3-video').extract(md, md), ['wan3.0-video', 'happywan']);
  assert.equal(
    source('wan3-video').snapshot(md, md),
    `models: happywan, wan3.0-video
model \`string\` (Required)
Model name. Example values: wan3.0-video, happywan.
input \`object\` (Required)
prompt \`string\` (Optional)
No more than 20,000 characters. See the prompt guide.
720P | 16:9 | 1280*720
9:16 | 720*1280
`,
  );
});

test('fields a page lays out in table rows are read as lines, not as one row', () => {
  const field = (name, text) => `<tr>\n<td>\n<strong>${name}</strong> \`string\` <strong>(Required)</strong>\n\n${text}\n</td>\n</tr>`;
  const md = apiPage(`${field('model', 'Model. Valid values: `wan2.7-image`.')}\n${field('size', '- 1K and 2K (default)')}`);
  assert.equal(
    source('wan-image').snapshot(md, md),
    'models: wan2.7-image\nmodel `string` (Required)\nModel. Valid values: `wan2.7-image`.\nsize `string` (Required)\n- 1K and 2K (default)\n',
  );
});

test('a page that lost its table, its request body or its plan fails its source instead of reading as empty', () => {
  const md = '# Models\n\nThis page has moved.\n';
  for (const [key, says] of [['prices', /price table/], ['happywan', /Request body/], ['retirements', /offline plan/]]) {
    assert.throws(() => source(key).snapshot(md, md), says, key);
  }
});
