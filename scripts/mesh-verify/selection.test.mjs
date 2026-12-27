// node --test scripts/mesh-verify/selection.test.mjs
//
// Which cases `--fixtures` and `--formats` leave. A name that matches nothing
// used to end in "0/0 cases pass" and exit 0.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { selectCases } from './selection.mjs';

const manifest = {
  fixtures: { quad: {}, textured: {} },
  cases: [
    { fixture: 'quad', from: 'scene', to: 'glb' },
    { fixture: 'quad', from: 'glb', to: 'obj' },
    { fixture: 'textured', from: 'glb', to: 'dae-keep' },
    { fixture: 'textured', from: 'glb', to: 'usdz-crate' },
  ],
};
const picked = (filters) => selectCases(manifest, filters).map(({ raw, c }) => `${c.fixture} ${c.from}>${raw.to} as ${c.to}`);

test('with no filter every case is run, a variant read as its plain format', () => {
  assert.deepEqual(picked({}), ['quad scene>glb as glb', 'quad glb>obj as obj', 'textured glb>dae-keep as dae', 'textured glb>usdz-crate as usdz']);
});

test('the filters narrow by fixture and by both formats of a conversion', () => {
  assert.deepEqual(picked({ fixtures: ['quad'] }), ['quad scene>glb as glb', 'quad glb>obj as obj']);
  assert.deepEqual(picked({ formats: ['glb', 'dae'] }), ['quad scene>glb as glb', 'textured glb>dae-keep as dae']);
  assert.deepEqual(picked({ formats: ['obj', 'glb'], fixtures: ['quad'] }), ['quad scene>glb as glb', 'quad glb>obj as obj']);
});

test('a filter that names something the matrix lacks, or leaves no case, is refused', () => {
  assert.throws(() => picked({ fixtures: ['qaud'] }), /no fixture qaud in the matrix; it has quad, textured/);
  assert.throws(() => picked({ fixtures: ['quad', 'qaud'] }), /no fixture qaud/);
  assert.throws(() => picked({ formats: ['gbl'] }), /no format gbl in the matrix; it has dae, glb, obj, usdz/);
  assert.throws(() => picked({ formats: ['obj'] }), /no case is left/);
  assert.throws(() => picked({ fixtures: [''] }), /no fixture/);
  assert.throws(() => selectCases({ fixtures: {}, cases: [] }, {}), /the matrix has no case/);
  assert.deepEqual(selectCases({ fixtures: {}, cases: [], import_errors: ['a.obj: empty'] }, {}), [], 'the refused imports are still reported');
});
