/**
 * How much of the visitor's computer the diagram may take. No import here:
 * scripts/diagram.test.mjs reads the file as it is.
 */

/** Per-device render budget. Phones / low-end machines render fewer frames. */
export interface Budget {
  /** The most device pixels drawn for a CSS pixel. */
  dprCap: number;
  /** The least time between two drawn frames, in ms. */
  minFrameMs: number;
}

/**
 * 1.5 device pixels for a CSS pixel are barely softer than 2, at half the work.
 * 60 frames a second look the same as the 120 or more a fast screen asks for;
 * a phone or a small machine gets 40.
 */
export function budgetFor(device: { coarsePointer: boolean; narrow: boolean; cores: number; memory: number }): Budget {
  const small = device.coarsePointer || device.narrow || device.cores <= 4 || device.memory <= 4;
  // A little under a frame, or a frame that comes a hair early waits for the next.
  return { dprCap: 1.5, minFrameMs: 1000 / (small ? 40 : 61) };
}

/**
 * Whether WebGL draws with the processor, by the renderer's name: where there is
 * no graphics card, or the browser may not use it (a virtual desktop, a remote
 * session). It gets half a frame a second out of eight whole cores.
 */
export function drawnByProcessor(renderer: string): boolean {
  return /swiftshader|llvmpipe|softpipe|basic render/i.test(renderer);
}
