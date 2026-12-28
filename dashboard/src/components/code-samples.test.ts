import { afterEach, describe, expect, it, vi } from 'vitest';
import * as sdk from '@litegen/sdk';
import { curl, imageSamples } from './code-samples';

const ADDRESS = 'https://gen.example.com/api';
const codeOf = (id: string, apiKey?: string) => imageSamples({ address: ADDRESS, model: 'mock/visual-image-gen', apiKey }).find(s => s.id === id)!.code;


describe('the samples of a first request', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('are one request to this gateway, in every way to make it', () => {
    const samples = imageSamples({ address: ADDRESS, model: 'mock/visual-image-gen' });
    expect(samples.map(s => s.id)).toEqual(['curl', 'typescript', 'python', 'openai']);
    for (const { id, code } of samples) {
      expect(code, id).toContain(ADDRESS);
      expect(code, id).toContain('mock/visual-image-gen');
      expect(code, id).toContain('LITEGEN_API_KEY');
    }
    // OpenAI's SDK adds its routes behind the version.
    expect(codeOf('openai')).toContain(`base_url="${ADDRESS}/v1"`);
  });

  it('hold the key itself only while it is given', () => {
    for (const { id, code } of imageSamples({ address: ADDRESS, model: 'mock/visual-image-gen', apiKey: 'sk_live_once' })) {
      expect(code, id).toContain('sk_live_once');
      expect(code, id).not.toContain('LITEGEN_API_KEY');
    }
  });

  it('as TypeScript, are what the SDK sends', async () => {
    const asked: Array<{ url: string; init: RequestInit }> = [];
    vi.stubGlobal('fetch', async (input: string | URL, init: RequestInit) => {
      asked.push({ url: String(input), init });
      return Response.json({ id: 'litegen-img-1', created: 1, model: 'mock/visual-image-gen', provider: 'mock', data: [{ url: 'https://files.example.com/1.png' }], usage: { cost_usd: 0 } });
    });
    const said: unknown[] = [];
    const [first, ...rest] = codeOf('typescript').split('\n');
    expect(first).toBe("import { LiteGenClient } from '@litegen/sdk';");
    // The rest is plain JavaScript, so it runs here as it stands.
    const run = new Function('LiteGenClient', 'process', 'console', `return (async () => {${rest.join('\n')}})()`);
    await run(sdk.LiteGenClient, { env: { LITEGEN_API_KEY: 'sk_live_mine' } }, { log: (x: unknown) => said.push(x) });
    expect(asked.map(a => a.url)).toEqual([`${ADDRESS}/v1/images/generations`]);
    expect(new Headers(asked[0].init.headers).get('authorization')).toBe('Bearer sk_live_mine');
    expect(JSON.parse(asked[0].init.body as string)).toEqual({ model: 'mock/visual-image-gen', prompt: 'a red fox in the snow' });
    expect(said).toEqual(['https://files.example.com/1.png']);
  });

  it('survive a shell: a quote in the body ends no quoted text', () => {
    const command = curl({ address: ADDRESS, route: '/v1/images/generations', body: { model: 'm', prompt: "a fox's den" } });
    expect(command).toContain(String.raw`a fox'\''s den`);
    expect(command.startsWith(`curl -sS ${ADDRESS}/v1/images/generations \\\n`)).toBe(true);
  });
});
