// Stability AI retired its image, 3D and v1 APIs on 2026-12-10, so its
// definition maps no model and reads only the release notes, where an image API
// that comes back would be announced.
import { test } from 'node:test';
import assert from 'node:assert/strict';

import stability from '../providers/stability.mjs';

const NOTES = `> Fetch the complete documentation index at: https://docs.stability.ai/llms.txt

# Release Notes

**December 16, 2026**

Signature Models (beta)

Signature Models are now in beta on the Stability AI API.

**How it works**: create a Signature Model, upload your tracks.

**December 10, 2026**

Image, 3D and legacy API retirement

As of December 10, 2026, at 11:59 PM EST, we've retired our image, 3D and legacy APIs:

* **Stable Image**: every endpoint under \`/v2beta/stable-image\`.
`;

test('stability watches its release notes and nothing that outlived the API', () => {
  assert.deepEqual(stability.models, {});
  assert.deepEqual(stability.sources.map((s) => s.key), ['release-notes']);
});

test('each release note is its date and title; bold text inside one is not a note', () => {
  const [source] = stability.sources;
  assert.equal(source.snapshot(NOTES), 'December 16, 2026 · Signature Models (beta)\nDecember 10, 2026 · Image, 3D and legacy API retirement\n');
});

test('a restructured page fails the source instead of reading as no news', () => {
  assert.throws(() => stability.sources[0].extract('# Release Notes\n\nDecember 16, 2026: Signature Models\n'), /restructured/);
});
