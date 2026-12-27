import { describe, expect, it } from 'vitest';
import type { ResultTileState } from './types';
import { fileOfTile } from './tile-file';

const tile = (more: object) => ({ key: 'm#0', modelId: 'mock/mesh-3d', index: 0, status: 'done', mediaType: 'image', request: {}, id: 'litegen-3d-a15b7d61-e4e7', ...more }) as unknown as ResultTileState;

describe('the file of a Compare tile', () => {
  it('is the picture or the clip, wherever it is', () => {
    expect(fileOfTile(tile({ url: 'https://x/a.png', b64_json: 'iVBO', content_type: 'image/png', expires_at: 'soon' }))).toEqual({
      url: 'https://x/a.png', b64: 'iVBO', mime: 'image/png', until: 'soon', name: 'mesh-3d-a15b7d61.png', place: { generationId: 'litegen-3d-a15b7d61-e4e7', index: 0 },
    });
  });

  it('is the mesh among a 3D result’s files, by the place it has there', () => {
    const assets = [{ kind: 'preview', url: 'https://x/p.png', format: 'png' }, { kind: 'mesh', url: 'https://x/m.glb', format: 'glb' }];
    expect(fileOfTile(tile({ mediaType: 'model3d', assets, url: 'https://x/m.glb' }))).toMatchObject({ url: 'https://x/m.glb', name: 'mesh-3d-a15b7d61.glb', place: { index: 1 } });
  });

  it('has no place where the answer named no generation', () => {
    expect(fileOfTile(tile({ id: undefined, url: 'https://x/a.png' }))).toMatchObject({ name: 'mesh-3d.png', place: undefined });
  });
});
