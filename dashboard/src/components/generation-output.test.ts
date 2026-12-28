import { describe, expect, it } from 'vitest';
import type { Generation, RequestArtifact } from '@litegen/sdk';
import { whenText } from '../dates';
import { artifactNote, deleteTarget, filesDeleted, isRunning, promptOf, resolvesViaGeneration, videoResultIsImage } from './generation-output';

describe('isRunning', () => {
  it.each(['pending', 'processing'])('%s may still change by itself', status => {
    expect(isRunning(status)).toBe(true);
  });
  it.each(['completed', 'failed', 'cancelled', 'a status added later'])('%s is not asked about again', status => {
    expect(isRunning(status)).toBe(false);
  });
});

describe('promptOf', () => {
  const of = (metadata: unknown) => promptOf({ metadata } as Generation);
  it('is what the request asked for, as the row keeps it', () => {
    expect(of({ request: { prompt: 'a fox' } })).toBe('a fox');
  });
  it('is nothing for a mesh made from pictures, a row whose request was deleted or left out, and what is no text', () => {
    for (const metadata of [{ request: { prompt: null } }, { request: {} }, { assets: [] }, null, undefined, { request: { prompt: { en: 'a fox' } } }]) expect(of(metadata)).toBe('');
  });
});

describe('filesDeleted', () => {
  const row = (over: Partial<Generation>) => ({ id: 'litegen-img-1', ...over }) as Generation;

  it('is nothing while the files are kept', () => {
    expect(filesDeleted(row({}))).toBe('');
    expect(filesDeleted(row({ files_deleted_at: null }))).toBe('');
  });

  it('says when they went, and that the application keeps files only so long', () => {
    const at = '2026-12-01T10:00:00Z';
    expect(filesDeleted(row({ files_deleted_at: at, files_deleted_reason: 'deleted' }))).toBe(`Its files were deleted on ${whenText(at)}.`);
    expect(filesDeleted(row({ files_deleted_at: at, files_deleted_reason: 'retention' }))).toContain('kept them as long as it does');
    expect(filesDeleted(row({ files_deleted_at: at, files_deleted_reason: 'local_store' })), 'nobody chose that').toContain('nobody had set how long');
  });

  it('says how many could not be deleted, and that they stay where they are', () => {
    const gone = { files_deleted_at: '2026-12-01T10:00:00Z', files_deleted_reason: 'deleted' };
    expect(filesDeleted(row({ ...gone, files_left: 1 }))).toContain('1 file could not be');
    expect(filesDeleted(row({ ...gone, files_left: 3 }))).toContain('3 files could not be');
    expect(filesDeleted(row({ ...gone, files_left: 0 }))).not.toContain('could not');
  });
});

function artifact(over: Partial<RequestArtifact>): RequestArtifact {
  return {
    request_id: 'litegen-3d-1',
    media_type: 'model3d',
    prompt: 'a chair',
    negative_prompt: null,
    params_json: null,
    refs_meta_json: null,
    output_kind: 'url',
    output_value: null,
    output_mime: null,
    output_truncated: false,
    error_message: null,
    created_at: '2026-09-11T00:00:00Z',
    ...over,
  };
}

describe('resolvesViaGeneration', () => {
  it('resolves an async 3D artifact with no output URL', () => {
    expect(resolvesViaGeneration(artifact({ media_type: 'model3d' }))).toBe(true);
  });

  it('resolves an async video artifact with no output URL (null or empty)', () => {
    expect(resolvesViaGeneration(artifact({ media_type: 'video', output_value: null }))).toBe(true);
    expect(resolvesViaGeneration(artifact({ media_type: 'video', output_value: '' }))).toBe(true);
  });

  it('always resolves a 3D artifact — its asset list only lives on the generation row', () => {
    expect(resolvesViaGeneration(artifact({ media_type: 'model3d', output_value: 'https://x/mesh.glb' }))).toBe(true);
  });

  it('does not resolve a video artifact whose URL is already known', () => {
    expect(resolvesViaGeneration(artifact({ media_type: 'video', output_value: 'https://x/v.mp4' }))).toBe(false);
  });

  it('does not resolve images, errors, or base64 outputs', () => {
    expect(resolvesViaGeneration(artifact({ media_type: 'image' }))).toBe(false);
    expect(resolvesViaGeneration(artifact({ media_type: 'video', output_kind: 'error' }))).toBe(false);
    expect(resolvesViaGeneration(artifact({ media_type: 'model3d', output_kind: 'b64' }))).toBe(false);
  });

  it('does not resolve a cache hit or a deleted output', () => {
    expect(resolvesViaGeneration(artifact({ media_type: 'image', output_kind: 'generation', output_value: 'litegen-img-1' }))).toBe(false);
    expect(resolvesViaGeneration(artifact({ media_type: 'model3d', output_kind: 'deleted' }))).toBe(false);
  });
});

describe('artifactNote', () => {
  it('names the generation a cache hit was served, which holds its image', () => {
    expect(artifactNote(artifact({ media_type: 'image', output_kind: 'generation', output_value: 'litegen-img-abc' }))).toEqual({
      testId: 'trace-visual-from-cache',
      text: 'Served from the cache: generation litegen-img-abc',
    });
  });

  it('says an output whose files were deleted is gone, and what stays', () => {
    expect(artifactNote(artifact({ media_type: 'image', output_kind: 'deleted', output_value: null }))).toEqual({
      testId: 'trace-visual-deleted',
      text: 'Deleted: the files of this output were deleted, so LiteGen keeps no copy of it. The prompt and params stay.',
    });
  });

  it.each(['b64', 'url', 'error', 'not_kept'])('has nothing to say for %s, which the tab shows itself', kind => {
    expect(artifactNote(artifact({ media_type: 'image', output_kind: kind, output_value: 'x' }))).toBeNull();
  });
});

describe('deleteTarget', () => {
  it("deletes a cache hit's generation, and asks naming it", () => {
    const target = deleteTarget('litegen-img-hit', artifact({ request_id: 'litegen-img-hit', media_type: 'image', output_kind: 'generation', output_value: 'litegen-img-made' }));
    expect(target.generationId).toBe('litegen-img-made');
    expect(target.confirm).toContain('from generation litegen-img-made');
    expect(target.confirm).toContain('every request served from it');
  });

  it('deletes the generation of any other request, itself', () => {
    const expected = { generationId: 'litegen-img-1', confirm: "This generation’s files and its prompt are deleted for good. Its billing record stays." };
    expect(deleteTarget('litegen-img-1', artifact({ request_id: 'litegen-img-1', media_type: 'image', output_kind: 'b64', output_value: 'AAAA' }))).toEqual(expected);
    expect(deleteTarget('litegen-img-1', null)).toEqual(expected);
  });
});

describe('videoResultIsImage', () => {
  it('trusts an image/* mime (the VisualTab GIF case)', () => {
    expect(videoResultIsImage('/mock/video/abc', 'image/gif')).toBe(true);
  });
  it('does not treat a video mime as an image', () => {
    expect(videoResultIsImage('https://x/a.gif', 'video/mp4')).toBe(false);
  });
  it.each([
    'https://cdn.example/out/clip.gif',
    'https://cdn.example/out/CLIP.GIF?sig=abc',
    'https://cdn.example/out/clip.webp#t=1',
    'data:image/gif;base64,R0lGOD',
  ])('recognises an image result by URL: %s', url => {
    expect(videoResultIsImage(url)).toBe(true);
  });
  it.each([
    'https://cdn.example/out/clip.mp4',
    'https://cdn.example/out/clip',
    '/mock/video/abc',
    'data:video/mp4;base64,AAAA',
  ])('treats %s as video', url => {
    expect(videoResultIsImage(url)).toBe(false);
  });
  it('is false with no URL', () => {
    expect(videoResultIsImage(null)).toBe(false);
    expect(videoResultIsImage(undefined)).toBe(false);
  });
});
