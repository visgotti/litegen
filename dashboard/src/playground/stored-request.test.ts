import { describe, expect, it } from 'vitest';
import type { Generation, RequestArtifact, RequestLog } from '@litegen/sdk';
import { refsFromBody } from './params';
import { storedRequest } from './stored-request';

const log = { model: 'mock/all-params-image' } as RequestLog;
const made = (request: object) => ({ metadata: { request } }) as unknown as Generation;
const kept = (params_json: object, more: object = {}) => ({ prompt: 'a red fox', negative_prompt: null, params_json, refs_meta_json: null, ...more }) as unknown as RequestArtifact;

describe('a logged request, to be made again or changed', () => {
  it('is put together of what the generation and the log each kept of it', () => {
    // An image's params are in the log alone, its seed on the generation alone; what was left out is null in both.
    const generation = made({ model: 'mock/all-params-image', prompt: 'a red fox', negative_prompt: 'snow', seed: 7, strict: false, n: 1, params: null, extra: { quality: 'x' }, reference_images: [], metadata: { project: 'p' } });
    const artifact = kept({ quality: 'hd', size: '1024x1024', style: null, extra: null, response_format: 'url', animations: [] });
    expect(storedRequest(log, generation, artifact)).toEqual({
      body: { model: 'mock/all-params-image', prompt: 'a red fox', negative_prompt: 'snow', seed: 7, strict: false, quality: 'hd', size: '1024x1024', extra: { quality: 'x' } },
      lost: 0,
    });
  });

  it('names its pictures as it did, and says how many weren’t kept', () => {
    const generation = made({
      model: 'mock/region-image', prompt: 'a key', strict: true,
      reference_images: [{ role: 'init', type: 'upload', upload_id: 'u1' }, { role: 'mask', type: 'url', url: 'https://x/m.png' }, { role: 'reference', type: 'generation', generation_id: 'g1' }, { role: 'reference', type: 'base64', sha256: 'ab', bytes: 9 }],
    });
    const { body, lost } = storedRequest(log, generation, null);
    expect(body.reference_images).toEqual([
      { role: 'init', type: 'upload', value: 'u1' }, { role: 'mask', type: 'url', value: 'https://x/m.png' }, { role: 'reference', type: 'generation', value: 'g1' },
    ]);
    expect(lost).toBe(1);
    expect(refsFromBody(body).map(r => [r.role, r.type, r.value]), 'the form takes them all').toEqual([['init', 'upload', 'u1'], ['mask', 'url', 'https://x/m.png'], ['reference', 'generation', 'g1']]);
  });

  it('is what the log has where no generation was made: a request that failed', () => {
    const artifact = kept({ duration_seconds: 5, resolution: null }, { negative_prompt: 'blur', refs_meta_json: [{ role: 'init', kind: 'base64', source_summary: 'blob 2KB' }] });
    expect(storedRequest(log, null, artifact)).toEqual({ body: { model: 'mock/all-params-image', prompt: 'a red fox', negative_prompt: 'blur', duration_seconds: 5 }, lost: 1 });
    expect(storedRequest(log, null, null), 'of one litegen kept nothing of: its model').toEqual({ body: { model: 'mock/all-params-image' }, lost: 0 });
  });
});
