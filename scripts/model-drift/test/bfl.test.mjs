// BFL's price table is drawn by a component whose rates are a JS object in the
// page's own code, escaped inside the page's JSON payload; the .md twin has the
// table with its price cells empty.
import { test } from 'node:test';
import assert from 'node:assert/strict';

import bfl from '../providers/bfl.mjs';

const pricing = bfl.sources.find((s) => s.key === 'pricing');
const page = (rates) => `<!DOCTYPE html><html><body><table><tr><td>FLUX.2 [klein] 4B</td><td> credits</td></tr></table>
<script>self.__next_f.push([1,"{\\"compiledSource\\":\\"const Pricing=({endpoint,field=\`priceUnit\`})=>{const rates=${rates};const fallback=_jsx(\`a\`,{href:\`https://bfl.ai/pricing\`});const card=rates[endpoint]}\\"}"])</script></body></html>`;
const RATES = String.raw`{\"/v1/flux-3\":{standard:{t2v720:15,v2v720:21},draft:{t2v720:6}},\"/v1/flux-2-klein-4b\":{firstMpPrice:1.4,mpPrice:.1},\"/v1/flux-pro-1.0-fill\":{priceUnit:5}}`;

test('the pricing snapshot is one line per rate, in credits', () => {
  assert.equal(
    pricing.snapshot(page(RATES), page(RATES)),
    '/v1/flux-3 standard t2v720 15\n/v1/flux-3 standard v2v720 21\n/v1/flux-3 draft t2v720 6\n' +
      '/v1/flux-2-klein-4b firstMpPrice 1.4\n/v1/flux-2-klein-4b mpPrice 0.1\n/v1/flux-pro-1.0-fill priceUnit 5\n',
  );
  assert.deepEqual(pricing.extract(page(RATES), page(RATES)), ['/v1/flux-3', '/v1/flux-2-klein-4b', '/v1/flux-pro-1.0-fill']);
});

test('a page without its rate table fails the source instead of reading as no change', () => {
  assert.throws(() => pricing.extract(page('fetchRates()'), page('fetchRates()')), /rates/);
  assert.throws(() => pricing.extract('<html></html>', '<html></html>'), /rates/);
});

test('prices are an index: a new priced endpoint is a changed snapshot, never a new model id', () => {
  assert.equal(pricing.index, true);
  // Every BFL row's own endpoint, video included.
  assert.ok(['flux-3.1-image', 'flux-3.1-video', 'flux-3-video'].every((id) => Object.values(bfl.models).includes(id)));
});
