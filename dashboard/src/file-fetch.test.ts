import { describe, expect, it } from 'vitest';
import { storedFileFetch, type DownloadAsset } from './file-fetch';

const ROUTE = 'https://app.litegen.test/api/v1/generations/gen-1/assets/2';
const noClient: DownloadAsset = async () => { throw new Error('the client must not be used'); };

describe('storedFileFetch', () => {
  it("downloads litegen's file route through the dashboard's client", async () => {
    const calls: Array<[string, number, AbortSignal | undefined]> = [];
    const download: DownloadAsset = async (id, index, signal) => {
      calls.push([id, index, signal]);
      return new Blob([new Uint8Array([1, 2, 3])], { type: 'model/gltf-binary' });
    };
    const signal = new AbortController().signal;
    const res = await storedFileFetch(download, link => link, async () => { throw new Error('plain fetch must not be used'); })(ROUTE, { signal });
    expect(calls).toEqual([['gen-1', 2, signal]]);
    expect(res.ok).toBe(true);
    expect(res.headers.get('content-type')).toBe('model/gltf-binary');
    expect(new Uint8Array(await res.arrayBuffer())).toEqual(new Uint8Array([1, 2, 3]));
  });

  it("answers with the API's HTTP status when the download is refused", async () => {
    const refused = Object.assign(new Error('forbidden'), { status: 403 });
    const res = await storedFileFetch(async () => { throw refused; }, link => link)(ROUTE);
    expect(res.ok).toBe(false);
    expect(res.status).toBe(403);
  });

  it('rethrows a failure that never reached the API, as fetch would', async () => {
    const offline = new TypeError('Failed to fetch');
    await expect(storedFileFetch(async () => { throw offline; }, link => link)(ROUTE)).rejects.toBe(offline);
  });

  it('fetches every other URL as it is', async () => {
    const seen: unknown[] = [];
    const plain: typeof fetch = async (input, init) => {
      seen.push(input, init);
      return new Response('ok');
    };
    const init = { headers: { accept: '*/*' } };
    const res = await storedFileFetch(noClient, link => link, plain)('https://cdn.example/model.glb', init);
    expect(await res.text()).toBe('ok');
    expect(seen).toEqual(['https://cdn.example/model.glb', init]);
  });

  it('fetches a file the gateway serves to anybody where the page reaches it', async () => {
    const seen: unknown[] = [];
    const plain: typeof fetch = async input => {
      seen.push(input);
      return new Response('ok');
    };
    const here = (link: string) => link.replace('http://127.0.0.1:4000', 'http://localhost:4000');
    const get = storedFileFetch(noClient, here, plain);
    for (const input of ['http://127.0.0.1:4000/v1/models3d/assets/a.glb', new URL('http://127.0.0.1:4000/v1/models3d/assets/b.glb')]) expect((await get(input)).ok).toBe(true);
    expect(seen).toEqual(['http://localhost:4000/v1/models3d/assets/a.glb', 'http://localhost:4000/v1/models3d/assets/b.glb']);
  });
});
