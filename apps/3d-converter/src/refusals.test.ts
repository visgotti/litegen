import { describe, expect, it } from 'vitest';
import { formats } from '@litegen/3d-converter';
import { refusal } from './refusals';

const all = formats();

describe('refusal', () => {
  it('tells a person whose file is no 3D model of ours what the converter takes, and what to do', () => {
    // The converter's own words are for a program: "pass `from`".
    const error = { code: 'format_unrecognized', message: "the input's format could not be recognised from its bytes or its name; pass `from`" } as const;
    const said = refusal(error, ['scenes/chair.blend'], all);
    expect(said).toMatch(/^chair\.blend isn't a format the converter reads\. It takes glb, .* and \w+\./);
    for (const { format } of all) expect(said).toContain(format);
    expect(said).toContain('as glb');
    expect(said).not.toMatch(/`|pass/);
    expect(refusal(error, ['a.blend', 'b.step'], all)).toMatch(/^None of these files is in a format/);
    // Before the converter has said what it reads.
    expect(refusal(error, ['a.blend'], [])).not.toContain('It takes');
  });

  it('leaves the words for a model that is broken as they are: they say what is wrong with it', () => {
    const message = 'malformed mesh: chunk at offset 12 declares 4096 bytes but only 80 remain';
    expect(refusal({ code: 'mesh_malformed', message }, ['corrupt.glb'], all)).toBe(message);
  });
});
