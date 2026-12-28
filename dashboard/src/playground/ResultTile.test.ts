import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { ResultTileState } from './types';

// The tiles reach the shared SDK client (whose module body reads
// localStorage) through the file-route hook; a plain URL never calls it.
vi.mock('../sdk-client', () => ({ client: {}, API_BASE: 'http://localhost:4000' }));
vi.stubGlobal('window', { location: new URL('http://localhost:4000/playground') });
const { default: ResultTile } = await import('./ResultTile');

const drawn = (tile: Partial<ResultTileState>) => renderToStaticMarkup(createElement(ResultTile, {
  tile: { key: 'm#0', modelId: 'fal/m', index: 0, status: 'done', mediaType: 'image', request: { model: 'fal/m', prompt: 'a fox' }, ...tile } as ResultTileState,
  onRerun: () => {}, onOpen: () => {},
}));

/** What a tile shows under its result: the charge, the time, and what tells it from its copies. */
function metaOf(markup: string): string {
  const meta = markup.match(/<div class="pg-tile-meta">(.*?)<\/div>/)?.[1] ?? '';
  return meta.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim();
}

describe('a Compare tile', () => {
  // A charge as the server gave it (fal flux-2-klein at 256x256): three
  // fixed decimals showed it as "$0.000".
  it('shows a sub-cent charge with every digit it has, of any kind of result', () => {
    expect(metaOf(drawn({ url: 'https://cdn.example/fox.png', costUsd: 0.00033, latencyMs: 900 }))).toBe('$0.00033 900 ms');
    expect(metaOf(drawn({ mediaType: 'model3d', status: 'error', error: 'no', costUsd: 0.00033, latencyMs: 4200 }))).toBe('$0.00033 4.2 s');
  });

  it('says the seed that was sent, since the copies of one model differ in nothing else', () => {
    expect(metaOf(drawn({ url: 'https://cdn.example/fox.png', request: { model: 'fal/m', prompt: 'a fox', seed: 8 } }))).toBe('seed 8');
  });

  it('says until when its files are kept, where they are deleted some day', () => {
    expect(metaOf(drawn({ url: 'https://cdn.example/fox.png', costUsd: 0, keptUntil: '2020-01-03T10:00:00Z' }))).toBe('$0.00 kept until Jan 3, 2020');
  });

  it('plays a clip, and shows how far one is that is still being made', () => {
    expect(drawn({ mediaType: 'video', url: 'https://cdn.example/fox.mp4' })).toMatch(/<video[^>]* src="https:\/\/cdn\.example\/fox\.mp4"/);
    expect(drawn({ mediaType: 'video', status: 'polling', progress: 40 })).toContain('Generating… 40%');
  });

  it('opens large once there is something to see, and says so where a finished answer held nothing', () => {
    expect(drawn({ url: 'https://cdn.example/fox.png' })).toContain('Open large');
    for (const [mediaType, said] of [['image', 'completed without an image'], ['video', 'completed without a clip'], ['model3d', 'completed without a mesh asset']] as const) {
      const markup = drawn({ mediaType, assets: [] });
      expect(markup).toContain(said);
      expect(markup).not.toContain('Open large');
    }
  });
});
