// A shutdown the vendor's own docs announce reads as `missing`, not as a
// model still listed (Google/OpenAI audit D1–D3, 2026-10-30).
import { test } from 'node:test';
import assert from 'node:assert/strict';

import { shutDownIds, allStrings } from '../extract.mjs';
import openai from '../providers/openai.mjs';

test('shutDownIds reads the ids a page says were shut down, not their replacements', () => {
  const veo =
    'Veo 3.1 Preview (`veo-3.1-generate-preview`, `veo-3.1-fast-generate-preview`, and `veo-3.1-lite-generate-preview`) in the Gemini API was [shut down](/gemini-api/docs/deprecations) on **October 22, 2026** . Migrate to [Gemini Omni Flash](/x) (`gemini-omni-1.1-flash`) or the GA models.';
  assert.deepEqual(shutDownIds(veo).sort(), ['veo-3.1-fast-generate-preview', 'veo-3.1-generate-preview', 'veo-3.1-lite-generate-preview']);
});

test('shutDownIds reads a spec description, sentence by sentence', () => {
  const prose = 'The model to use. Defaults to `gpt-image-2`. `gpt-image-1` was shut down on October 23, 2026. Use `gpt-image-2.5-sunburst` or `gpt-image-2.5-flare` instead.';
  assert.deepEqual(shutDownIds(prose), ['gpt-image-1']);
});

test('shutDownIds ignores a shutdown still to come', () => {
  assert.deepEqual(shutDownIds('`gpt-image-1-mini` will be shut down on December 1, 2026.'), []);
  assert.deepEqual(shutDownIds('`a` has been shut down. `b` remains.'), ['a']);
});

test('allStrings collects every string in a parsed document', () => {
  assert.deepEqual(allStrings({ a: 'x', b: [1, 'y', { c: 'z' }] }).sort(), ['x', 'y', 'z']);
});

test('the OpenAI spec does not list a model its own prose says was shut down', () => {
  const spec = {
    paths: {
      '/images/generations': { post: { requestBody: { content: { 'application/json': { schema: { properties: { model: {
        description: '`gpt-image-1` was shut down on October 23, 2026. Use `gpt-image-2` instead.',
        enum: ['gpt-image-2', 'gpt-image-1'],
      } } } } } } } },
      '/images/edits': { post: { requestBody: { content: { 'multipart/form-data': { schema: { properties: { model: { enum: ['gpt-image-2', 'gpt-image-1'] } } } } } } } },
    },
  };
  const openapi = openai.sources.find((s) => s.key === 'openapi');
  assert.deepEqual(openapi.extract(spec), ['gpt-image-2']);
});

// Since 2026-12 the spec says it per enum value, in words that no longer quote
// the id: "GPT Image 1 was shut down on October 23, 2026." So `gpt-image-1`,
// two months gone, read as a new model.
test("the OpenAI spec's own enum deprecations say which ids are gone, and which only will be", () => {
  const model = {
    anyOf: [{ type: 'string' }, {
      type: 'string',
      enum: ['gpt-image-2', 'gpt-image-2.6-flare', 'gpt-image-1', 'gpt-image-1.5', 'dall-e-3'],
      'x-openai-enum-deprecations': {
        'gpt-image-1': { message: 'GPT Image 1 was shut down on October 23, 2026. Use gpt-image-2.6-sunburst or gpt-image-2.6-flare instead.' },
        'dall-e-3': { message: 'This model was retired on May 12, 2026. Use a GPT image model instead.' },
        'gpt-image-1.5': { message: 'Announced shutdown date: 2020-12-01. See https://developers.openai.com/api/docs/deprecations for details and recommended replacements.' },
        'gpt-image-2': { message: 'Announced shutdown date: 2999-02-10. See https://developers.openai.com/api/docs/deprecations for details and recommended replacements.' },
      },
    }],
  };
  const op = (type) => ({ post: { requestBody: { content: { [type]: { schema: { properties: { model } } } } } } });
  const spec = { paths: { '/images/generations': op('application/json'), '/images/edits': op('multipart/form-data') } };
  const openapi = openai.sources.find((s) => s.key === 'openapi');
  assert.deepEqual(openapi.extract(spec), ['gpt-image-2', 'gpt-image-2.6-flare']);
});

// 2026-12-23: the row read as `changed` for an anchor and a column width.
test("the OpenAI lifecycle snapshot keeps a row's words, not its anchors or padding", () => {
  const lifecycle = openai.sources.find((s) => s.key === 'lifecycle');
  const page = [
    '| Shutdown date    | Affected model                  | Status     | Recommended replacement   | Notice date  |',
    '| ---------------- | ------------------------------- | ---------- | ------------------------- | ------------ |',
    '| **Feb 10, 2027** | <a id="2026-11-10-gpt-image-2"></a>`gpt-image-2`, `gpt-image-2-2026-04-21`       | Deprecated | `gpt-image-2.6-sunburst` or `gpt-image-2.6-flare` | Nov 10, 2026 |',
    '| **Dec 1, 2026**  | `chatgpt-image-latest`          | Shutdown   | `gpt-image-2`             | Jun 2, 2026  |',
  ].join('\n');
  assert.equal(
    lifecycle.snapshot(page, '', { ours: ['gpt-image-2'] }),
    '| **Feb 10, 2027** | `gpt-image-2`, `gpt-image-2-2026-04-21` | Deprecated | `gpt-image-2.6-sunburst` or `gpt-image-2.6-flare` | Nov 10, 2026 |',
  );
});
