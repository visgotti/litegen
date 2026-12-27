/**
 * How a suite records: slowed down, on video and traced, so a run can be
 * watched. `LITEGEN_E2E_FAST=1` turns all three off, to iterate. In CI nobody
 * watches: nothing is slowed down, and only a test that fails keeps its video
 * and its trace.
 */
export const FAST = Boolean(process.env.LITEGEN_E2E_FAST);

const SIZE = { width: 1280, height: 720 };

/** The `use` options they share; `trace` keeps a trace of every test as well. */
export function recording(trace = false) {
  if (FAST) return { viewport: SIZE, video: 'off', trace: 'off' } as const;
  if (process.env.CI) return { viewport: SIZE, video: { mode: 'retain-on-failure', size: SIZE }, trace: 'retain-on-failure' } as const;
  return {
    viewport: SIZE,
    video: { mode: 'on', size: SIZE },
    trace: trace ? 'on' : 'off',
    launchOptions: { slowMo: 250 },
  } as const;
}
