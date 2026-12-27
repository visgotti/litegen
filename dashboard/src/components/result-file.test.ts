import { describe, expect, it } from 'vitest';
import type { Generation } from '@litegen/sdk';
import { fileNameOf, storedFile, withExtension } from './result-file';

describe('the name a result is saved by', () => {
  const id = 'litegen-img-8871c801-ba80-41b2-9b24-e37e6f2f0393';

  it('says which model made it, and which of its results it is', () => {
    expect(fileNameOf({ model: 'fal/flux-2-pro', id, url: 'https://cdn.example/a/image_0.webp?sig=x' })).toBe('flux-2-pro-8871c801.webp');
    expect(fileNameOf({ model: 'kling/video-kling-v4', id: 'litegen-vid-a15b7d61-e4e7-484f-8112-00365460a183', url: 'https://x/video.mp4' })).toBe('video-kling-v4-a15b7d61.mp4');
  });

  it('numbers the pictures of an answer that holds several', () => {
    expect(fileNameOf({ model: 'mock/multiview-image', id, url: 'https://x/image_2.png', index: 2 })).toBe('multiview-image-8871c801-3.png');
  });

  it('has no ending where the address says none: the file’s type gives it one', () => {
    const name = fileNameOf({ model: 'mock/image-gen', id, url: `https://x/v1/generations/${id}/assets/0` });
    expect(name).toBe('image-gen-8871c801');
    expect(withExtension(name, 'image/jpeg')).toBe('image-gen-8871c801.jpg');
    expect(withExtension(name, 'video/quicktime')).toBe('image-gen-8871c801.mov');
    expect(withExtension('mesh.glb', 'model/gltf-binary'), 'one it has stays').toBe('mesh.glb');
    expect(withExtension(name, 'application/octet-stream'), 'nothing is made up').toBe(name);
  });

  it('is one a file can have, whatever the model is called', () => {
    expect(fileNameOf({ model: 'bedrock/stability.stable-image-ultra-v1:1', id })).toBe('stability.stable-image-ultra-v1-1-8871c801');
    expect(fileNameOf({ model: '', id: undefined })).toBe('result');
  });
});

describe('the file a generation keeps', () => {
  const g = (more: object) => ({ id: 'litegen-vid-a15b7d61-e4e7', model: 'mock/visual-video-gen', result_url: 'https://x/video.gif?sig=1', metadata: null, ...more }) as unknown as Generation;

  it('is its result, by name, by its place among the files, and until when its link works', () => {
    const metadata = { assets: [{ url: 'https://x/video.gif?sig=1', expires_at: '2026-12-27T10:00:00Z' }] };
    expect(storedFile(g({ metadata }))).toEqual({
      url: 'https://x/video.gif?sig=1', until: '2026-12-27T10:00:00Z', name: 'visual-video-gen-a15b7d61.gif', place: { generationId: 'litegen-vid-a15b7d61-e4e7', index: 0 },
    });
  });

  it('has a link that lasts where nothing says otherwise, whatever else the row holds', () => {
    for (const metadata of [null, { assets: 'none' }, { assets: [null, { url: 'https://x/other.png', expires_at: 'z' }] }]) expect(storedFile(g({ metadata }))?.until).toBeUndefined();
    expect(storedFile(g({ result_url: null }))).toBeNull();
  });
});
