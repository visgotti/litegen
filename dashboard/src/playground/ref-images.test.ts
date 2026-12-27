import { describe, expect, it } from 'vitest';
import {
  formatMiB,
  inlineBudget,
  isFetchableUrl,
  refsOfRoles,
  withoutInlineMasks,
  withoutInlineImage,
} from './ref-images';

describe('isFetchableUrl', () => {
  it('accepts absolute http(s) URLs', () => {
    expect(isFetchableUrl('https://img.test/chair.png')).toBe(true);
    expect(isFetchableUrl('http://img.test/chair.png?sig=abc')).toBe(true);
  });

  it('refuses what the server cannot fetch', () => {
    expect(isFetchableUrl('/relative/chair.png')).toBe(false);
    expect(isFetchableUrl('data:image/png;base64,iVBOR')).toBe(false);
    expect(isFetchableUrl('file:///etc/passwd')).toBe(false);
    expect(isFetchableUrl('javascript:alert(1)')).toBe(false);
    expect(isFetchableUrl('')).toBe(false);
  });
});

describe('how large an image may go inline', () => {
  it('come from the request-body limit the server serves, with the image inline at 4/3 its size', () => {
    // capabilities.max_request_bytes (N2): 25 MiB today, less a megabyte for
    // the rest of the request, is an image of 18 MiB.
    expect(inlineBudget(25 * 1024 * 1024)).toBe(18 * 1024 * 1024);
    expect(inlineBudget(9 * 1024 * 1024)).toBe(6 * 1024 * 1024);
  });

  it('leave a whole budget inside the body the server takes', () => {
    const budget = inlineBudget(26_214_400);
    expect(Math.ceil((budget * 4) / 3)).toBeLessThan(26_214_400);
  });

  it('formats a size in MB', () => {
    expect(formatMiB(10 * 1024 * 1024)).toBe('10.0 MB');
  });
});

describe('what history keeps of a segmentation', () => {
  it('is its prompts, boxes and scores: neither the image nor the masks, which are as large', () => {
    const body = { model: 'mock/segment-image', image: 'data:image/png;base64,iVBORw0KGgo=', prompts: [{ type: 'point', x: 1, y: 2 }] };
    expect(withoutInlineImage(body)).toEqual({ model: 'mock/segment-image', prompts: [{ type: 'point', x: 1, y: 2 }] });
    const answer = { masks: [{ png_base64: 'iVBORw0KGgo=', box: { x: 0, y: 0, w: 1, h: 1 }, score: 0.9 }] };
    expect(withoutInlineMasks(answer)).toEqual({ masks: [{ box: { x: 0, y: 0, w: 1, h: 1 }, score: 0.9 }] });
  });

  it('is every other request as it was sent', () => {
    const body = { model: 'm', reference_images: [{ type: 'upload', value: 'up-1', role: 'init' }] };
    expect(withoutInlineImage(body)).toBe(body);
    expect(withoutInlineMasks(body)).toBe(body);
  });
});

describe('refsOfRoles', () => {
  it('leaves out references in a role the selected models no longer take', () => {
    // After a switch from an image-to-video model (first_frame) to an edit
    // model (init), the old first_frame upload is never sent, so it must not
    // count toward the new model's caps either.
    const refs = [
      { id: 'a', role: 'first_frame', type: 'base64' as const, value: 'data:image/png;base64,AAAA' },
      { id: 'b', role: 'init', type: 'url' as const, value: 'https://example.com/a.png' },
    ];
    expect(refsOfRoles(refs, [{ role: 'init' }]).map(r => r.id)).toEqual(['b']);
    expect(refsOfRoles(refs, [])).toEqual([]);
  });
});
