import { describe, expect, it, vi } from 'vitest';
import type { ModelInfo } from '@litegen/sdk';
import { CANCELLED, cancelledText, kindOfAnswer, resultOf, runAll, runKindOf, runOne, type Runner, type Told } from './run';

type Update = { id: string; status: string; progress?: number; error?: string; video_url?: string; assets?: Array<{ kind: string; url: string }> };

/** Lets every promise that can go on do so. */
const settled = () => new Promise(resolve => setTimeout(resolve, 0));

/** The API, with a job that goes through `updates`, one each time `step` is called. */
function fake(updates: Update[] = [{ id: 'job', status: 'completed', assets: [{ kind: 'mesh', url: 'm.glb' }] }]) {
  const cancel = vi.fn<(id: string) => Promise<unknown>>(async () => ({}));
  const image = vi.fn<() => Promise<unknown>>(async () => ({ data: [] }));
  let step = () => {};
  const jobs = {
    generate: () => ({ submitted: Promise.resolve({ id: 'job', status: 'pending', progress: 0 }), droppedParams: Promise.resolve(['size']) }),
    async *poll(_id: string, { signal }: { signal: AbortSignal }) {
      for (const update of updates) {
        await new Promise<void>((go, stop) => {
          step = go;
          signal.addEventListener('abort', () => stop(new Error('aborted')), { once: true });
        });
        yield update;
      }
    },
  };
  const api = { images: { generate: image, segment: async () => ({ masks: [] }) }, videos: jobs, models3d: jobs, generations: { cancel } } as unknown as Runner;
  return { api, cancel, image, step: async () => { await settled(); step(); await settled(); } };
}

describe('what a model makes', () => {
  it('is its medium, but for a segmentation, which answers masks', () => {
    const model = (media_type: string, task?: string) => ({ media_type, capabilities: { task } }) as unknown as ModelInfo;
    expect(runKindOf(model('image', 'generate'))).toBe('image');
    expect(runKindOf(model('image', 'segment'))).toBe('segment');
    expect(runKindOf(model('video', 'extend'))).toBe('video');
    expect(runKindOf(model('model3d', 'rig'))).toBe('model3d');
    expect(runKindOf(undefined)).toBe('image');
  });

  it('is told from an answer kept in history, whose model may be gone', () => {
    expect(kindOfAnswer({ assets: [], status: 'completed' })).toBe('model3d');
    expect(kindOfAnswer({ video_url: 'https://x/c.mp4' })).toBe('video');
    expect(kindOfAnswer({ masks: [] })).toBe('segment');
    expect(kindOfAnswer({ data: [{ url: 'https://x/a.png' }] })).toBe('image');
  });
});

describe('one job', () => {
  it('says what was dropped and how far it is, and resolves to the finished answer', async () => {
    const { api, step, cancel } = fake([{ id: 'job', status: 'processing', progress: 40 }, { id: 'job', status: 'completed', progress: 100, assets: [{ kind: 'mesh', url: 'm.glb' }] }]);
    const heard: unknown[] = [];
    const run = runOne(api, 'model3d', {}, { signal: new AbortController().signal, onJob: d => heard.push(d), onProgress: p => heard.push(p) });
    await step();
    await step();
    expect(await run).toMatchObject({ status: 'completed', assets: [{ url: 'm.glb' }] });
    expect(heard).toEqual([['size'], 0, 40, 100]);
    expect(cancel).not.toHaveBeenCalled();
  });

  it('is cancelled on the server when its person cancels it, and goes on there when the page is left', async () => {
    for (const [reason, asked] of [[CANCELLED, ['job']], [undefined, []]] as const) {
      const { api, cancel } = fake();
      const ctrl = new AbortController();
      const failed = expect(runOne(api, 'model3d', {}, { signal: ctrl.signal })).rejects.toThrow('aborted');
      await settled();
      ctrl.abort(reason);
      await failed;
      expect(cancel.mock.calls.map(c => c[0])).toEqual(asked);
    }
  });

  it('is cancelled too when the cancel came before the server had answered the submit', async () => {
    const { api, cancel } = fake();
    const ctrl = new AbortController();
    const failed = expect(runOne(api, 'model3d', {}, { signal: ctrl.signal })).rejects.toThrow(CANCELLED);
    ctrl.abort(CANCELLED);
    await failed;
    expect(cancel.mock.calls.map(c => c[0])).toEqual(['job']);
  });

  it('is left alone once it has finished, and a refused cancel is nobody’s error', async () => {
    const done = fake();
    const ctrl = new AbortController();
    const run = runOne(done.api, 'model3d', {}, { signal: ctrl.signal });
    await done.step();
    await run;
    ctrl.abort(CANCELLED);
    expect(done.cancel).not.toHaveBeenCalled();

    const late = fake();
    late.cancel.mockRejectedValue(new Error('409: not pending'));
    const stop = new AbortController();
    const raced = expect(runOne(late.api, 'model3d', {}, { signal: stop.signal })).rejects.toThrow('aborted');
    await settled();
    stop.abort(CANCELLED);
    await raced;
    await settled(); // an unhandled rejection would fail this run
    expect(late.cancel).toHaveBeenCalledOnce();
  });

  it('that failed, or completed with nothing to show, says so', async () => {
    const said = async (kind: 'video' | 'model3d', update: Update) => {
      const { api, step } = fake([update]);
      const why = runOne(api, kind, {}, { signal: new AbortController().signal }).then(() => '', (e: Error) => e.message);
      await step();
      return why;
    };
    expect(await said('model3d', { id: 'job', status: 'failed', error: 'the vendor said no' })).toBe('the vendor said no');
    expect(await said('video', { id: 'job', status: 'cancelled' })).toBe('The job ended cancelled.');
    expect(await said('video', { id: 'job', status: 'completed' })).toBe('completed without a video');
    expect(await said('model3d', { id: 'job', status: 'completed', assets: [{ kind: 'texture', url: 't.png' }] })).toBe('completed without a mesh asset');
  });
});

describe('what a tile shows of a finished answer', () => {
  const usage = { cost_usd: 0.123 };

  it('is the picture, the clip or the mesh, which generation it is, and what it cost', () => {
    expect(resultOf('image', { id: 'g1', data: [{ url: 'https://x/a.png', b64_json: 'iVBO', content_type: 'image/png' }], usage }))
      .toEqual({ id: 'g1', url: 'https://x/a.png', b64_json: 'iVBO', content_type: 'image/png', costUsd: 0.123 });
    expect(resultOf('video', { id: 'g2', video_url: 'https://x/c.mp4', usage })).toEqual({ id: 'g2', url: 'https://x/c.mp4', costUsd: 0.123 });
    const until = '2026-12-27T10:00:00Z';
    expect(resultOf('video', { id: 'g2', video_url: 'https://x/c.mp4?sig=1', video_url_expires_at: until }).expires_at, 'a signed link stops working').toBe(until);
    expect(resultOf('image', { data: [{ url: 'https://x/a.png?sig=1', expires_at: until }] }).expires_at).toBe(until);
    const assets = [{ kind: 'preview', url: 'https://x/p.png', format: 'png' }, { kind: 'mesh', url: 'https://x/m.glb', format: 'glb' }];
    expect(resultOf('model3d', { id: 'g3', assets, usage })).toEqual({ id: 'g3', assets, url: 'https://x/m.glb', costUsd: 0.123 });
  });

  it('is nothing of what the answer left out', () => {
    expect(resultOf('image', { data: [] })).toEqual({ id: undefined, url: undefined, b64_json: undefined, content_type: undefined, costUsd: undefined });
  });
});

describe('what is said of a cancelled run', () => {
  it('is that an image or a segmentation is made to its end all the same, and where it will be; a job is over', () => {
    expect(cancelledText('image')).toMatch(/still being made and billed.+ Generations/);
    expect(cancelledText('segment')).toMatch(/still being made and billed.+ Logs/);
    expect([cancelledText('video'), cancelledText('model3d')]).toEqual(['cancelled', 'cancelled']);
  });
});

describe('the requests of a Compare run', () => {
  const jobs = (n: number) => Array.from({ length: n }, (_, i) => ({ key: `m#${i}`, mediaType: 'image' as const, request: { i } }));

  it('are made four at a time, and each tile hears how its own went', async () => {
    const { api, image } = fake();
    const waiting: Array<() => void> = [];
    image.mockImplementation(() => new Promise(resolve => waiting.push(() => resolve({ data: [] }))));
    const heard = new Map<string, string[]>();
    const run = runAll(api, jobs(6), new AbortController().signal, (job, told) => {
      heard.set(job.key, [...heard.get(job.key) ?? [], 'status' in told ? told.status : 'progress']);
    });
    await settled();
    expect(image).toHaveBeenCalledTimes(4);
    waiting.shift()!();
    await settled();
    expect(image).toHaveBeenCalledTimes(5);
    while (waiting.length) { waiting.shift()!(); await settled(); }
    await run;
    expect([...heard.values()]).toEqual(Array(6).fill(['running', 'done']));
  });

  it('go on past one that failed', async () => {
    const { api, image } = fake();
    image.mockRejectedValueOnce(new Error('no key for this provider'));
    const ended: Told[] = [];
    await runAll(api, jobs(2), new AbortController().signal, (_, told) => { if ('latencyMs' in told) ended.push(told); });
    expect(ended).toMatchObject([{ status: 'error', why: new Error('no key for this provider') }, { status: 'done' }]);
  });

  it('are told of no more once stopped, and no more are made', async () => {
    const { api, image } = fake();
    const waiting: Array<() => void> = [];
    image.mockImplementation(() => new Promise(resolve => waiting.push(() => resolve({ data: ['late'] }))));
    const ctrl = new AbortController();
    const heard: Told[] = [];
    const run = runAll(api, jobs(9), ctrl.signal, (_, told) => heard.push(told));
    await settled();
    ctrl.abort(CANCELLED);
    waiting.forEach(answer => answer());
    await run;
    expect(heard).toEqual(Array(4).fill({ status: 'running' }));
    expect(image).toHaveBeenCalledTimes(4);
  });
});
