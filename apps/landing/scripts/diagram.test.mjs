/** What the home page's moving parts may cost a visitor, who most of the time isn't looking at them. */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { budgetFor, drawnByProcessor } from '../src/components/infra-flow/budget.ts';

const at = (path) => new URL(`../src/components/${path}`, import.meta.url);

test('the diagram is drawn at most 60 times a second, on the fastest screen too, and never at twice the pixels', () => {
  const big = budgetFor({ coarsePointer: false, narrow: false, cores: 16, memory: 32 });
  const small = budgetFor({ coarsePointer: true, narrow: true, cores: 8, memory: 8 });
  for (const hz of [60, 120, 144, 240]) {
    // Frames come every 1/hz s; one is drawn once the least pause since the last is over.
    let drawn = 0;
    let last = -Infinity;
    for (let i = 0; i < hz * 4; i += 1) {
      const now = (i * 1000) / hz;
      if (now - last >= big.minFrameMs) { drawn += 1; last = now; }
    }
    assert.ok(drawn / 4 <= 60.5 && drawn / 4 >= 45, `${hz} Hz: ${drawn / 4} a second`);
  }
  assert.ok(big.dprCap <= 1.5 && small.dprCap <= 1.5);
  assert.ok(small.minFrameMs >= 25);
});

test('without a graphics card there is the still drawing: the live one would take the whole processor', () => {
  for (const name of [
    'ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero) (0x0000C0DE)), SwiftShader driver)',
    'llvmpipe (LLVM 17.0.6, 256 bits)', 'softpipe', 'ANGLE (Microsoft, Microsoft Basic Render Driver Direct3D11 vs_5_0 ps_5_0, D3D11)',
  ]) assert.ok(drawnByProcessor(name), name);
  for (const name of ['ANGLE (Apple, ANGLE Metal Renderer: Apple M5 Pro, Unspecified Version)', 'Adreno (TM) 740', 'NVIDIA GeForce RTX 4060/PCIe/SSE2', 'Mesa Intel(R) UHD Graphics 620 (KBL GT2)', '']) {
    assert.ok(!drawnByProcessor(name), name);
  }
});

test('an animation without an end rests while it is out of view', () => {
  const sheets = readdirSync(at('.')).filter((f) => f.endsWith('.module.css'));
  const endless = sheets.filter((f) => /animation:[^;]*\binfinite\b/.test(readFileSync(at(f), 'utf8')));
  // The logo belt: what browsers skip out of view they don't move either.
  assert.deepEqual(endless, ['SocialProof.module.css']);
  assert.match(readFileSync(at('SocialProof.module.css'), 'utf8'), /\.marquee \{[^}]*content-visibility: auto/);
});
