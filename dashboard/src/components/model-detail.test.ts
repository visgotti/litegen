import { describe, expect, it } from 'vitest';
import type { ModelInfo, ModelSchema } from '@litegen/sdk';
import {
  EXAMPLE_IMAGE_BASE64,
  EXAMPLE_IMAGE_URL,
  buildCurl,
  capabilityLabel,
  capabilityLabels,
  catalogFacts,
  neededSetting,
  describePrompt,
  describeSpec,
  exampleBody,
  generationEndpoint,
  longPromptPrice,
  refRoleRows,
} from './model-detail';
import { calendarDay } from '../dates';

describe('capabilityLabels', () => {
  it('labels the 3D capability flags a model3d model reports', () => {
    const labels = capabilityLabels({
      supports_text_to_3d: true,
      supports_image_to_3d: true,
      supports_multiview_to_3d: true,
      supports_texture: true,
      supports_pbr: true,
      supports_rig: true,
    });
    expect(labels).toEqual([
      'Text → 3D',
      'Image → 3D',
      'Multiview → 3D',
      'Textures',
      'PBR materials',
      'Auto-rigging',
    ]);
  });

  it('still labels the image and video flags', () => {
    expect(capabilityLabels({ supports_text_to_image: true, supports_inpainting: true }))
      .toEqual(['Text → image', 'Inpainting']);
    expect(capabilityLabels({ supports_image_to_video: true })).toEqual(['Image → video']);
  });

  it('skips flags that are false or absent', () => {
    expect(capabilityLabels({ supports_text_to_3d: false, supports_image_to_image: false })).toEqual([]);
    expect(capabilityLabels({})).toEqual([]);
  });

  it('words a flag that is served later than the page was made by its name', () => {
    expect(capabilityLabel('supports_text_to_3d')).toBe('Text → 3D');
    expect(capabilityLabel('supports_time_travel')).toBe('time travel');
  });

  it('ignores keys that are not capability flags', () => {
    expect(capabilityLabels({ supported_sizes: ['1024x1024'], output_formats: ['glb'] })).toEqual([]);
  });
});

// Shaped like GET /v1/models/{id}'s fal 3D rows; the format list is a fixture
// for the rule (every format derivable), not a copy of today's catalog.
const trellis = {
  id: 'fal/trellis',
  // `max_length: 0`: the server's "this model takes no prompt".
  prompt: { required: false, max_length: 0 },
  capabilities: { image_to_3d: true },
  ref_inputs: { max_total: 1, default_role: 'init', roles: { init: { required: true, min_count: 1, max_count: 1 } } },
  params: {
    output_formats: {
      kind: 'string_array',
      enum_values: ['glb', 'obj', 'stl', 'ply'],
      derivable_values: ['glb', 'obj', 'stl', 'ply'],
      max_items: 1,
    },
  },
} as unknown as ModelSchema;

const rodin = {
  id: 'fal/hyper3d-rodin',
  prompt: { required: false, max_length: 1024 },
  capabilities: { text_to_3d: true, image_to_3d: true },
  ref_inputs: { max_total: 5, roles: { init: { required: false, min_count: 0, max_count: 5 } } },
} as unknown as ModelSchema;

const info = (id: string, media_type: string, capabilities: Record<string, unknown> = {}) =>
  ({ id, media_type, capabilities }) as unknown as ModelInfo;

describe('describeSpec', () => {
  it('says any combination is one job when every format shares it', () => {
    // The common case since litegen converts between all its containers.
    expect(describeSpec((trellis as unknown as { params: Record<string, Record<string, unknown>> }).params.output_formats))
      .toBe('string_array: glb | obj | stl | ply · any combination is one provider job');
  });

  it('states the provider-job budget when only some formats share the job', () => {
    expect(describeSpec({
      kind: 'string_array',
      enum_values: ['glb', 'usdz', 'fbx', 'obj'],
      derivable_values: ['glb', 'obj'],
      max_items: 1,
    })).toBe('string_array: glb | usdz | fbx | obj · 1 provider job (glb/obj share one)');
  });

  it('describes a format set the server names no shared job for', () => {
    expect(describeSpec({ kind: 'string_array', enum_values: ['glb', 'fbx'], max_items: 2 }))
      .toBe('string_array: glb | fbx · 2 provider jobs');
    expect(describeSpec({ kind: 'string_array', enum_values: ['glb'] })).toBe('string_array: glb');
  });

  it('says what is used when nothing is sent, which the listed price is for', () => {
    expect(describeSpec({ kind: 'int', min: 3, max: 45, default: 30 })).toBe('int 3–45 · default 30');
    expect(describeSpec({ kind: 'string', enum_values: ['480p', '1080p'], default: '1080p' })).toBe('string: 480p | 1080p · default 1080p');
    expect(describeSpec({ kind: 'int', values: [5, 10], min: 5, max: 10, default: 5 }), 'and only the values there are').toBe('int: 5 | 10 · default 5');
    expect(describeSpec({ kind: 'aspect_ratio', allowed: ['16:9'], default: null })).toBe('aspect_ratio: 16:9');
  });

  it('keeps the existing summaries for other kinds', () => {
    expect(describeSpec({ kind: 'string', enum_values: ['triangle', 'quad'] })).toBe('string: triangle | quad');
    expect(describeSpec({ kind: 'int', min: 100, max: 300000 })).toBe('int 100–300000');
    expect(describeSpec({ kind: 'bool', default: true })).toBe('bool (default true)');
    expect(describeSpec({})).toBe('value');
  });
});

describe('describePrompt', () => {
  it('says an image-only model does not use the prompt', () => {
    expect(describePrompt(trellis)).toBe('Not used: this model works from the input image');
  });

  it('says a text-or-image model takes it optionally, with its limit', () => {
    expect(describePrompt(rodin)).toBe('Optional when a reference image is attached · up to 1,024 characters');
  });

  it('says required otherwise', () => {
    expect(describePrompt({ prompt: { required: true } } as unknown as ModelSchema)).toBe('Required');
  });
});

describe('refRoleRows', () => {
  it('states each role in words', () => {
    expect(refRoleRows(trellis)).toEqual([{ role: 'init', label: 'Input image', rule: 'required · exactly 1' }]);
    expect(refRoleRows(rodin)).toEqual([{ role: 'init', label: 'Input image', rule: 'optional · up to 5' }]);
  });

  it('is empty for a model without image inputs, or before the schema loads', () => {
    expect(refRoleRows({} as ModelSchema)).toEqual([]);
    expect(refRoleRows(null)).toEqual([]);
  });
});

describe('exampleBody (Copy as curl)', () => {
  it('gives an image-only model its required image and no prompt', () => {
    // The old example — a bare prompt — is a 400 on TRELLIS.
    expect(exampleBody(info('fal/trellis', 'model3d'), trellis)).toEqual({
      model: 'fal/trellis',
      reference_images: [{ type: 'url', value: EXAMPLE_IMAGE_URL, role: 'init' }],
    });
  });

  it('gives a text-or-image model a prompt only', () => {
    expect(exampleBody(info('fal/hyper3d-rodin', 'model3d'), rodin)).toEqual({
      model: 'fal/hyper3d-rodin',
      prompt: 'a weathered bronze statue of a fox',
    });
  });

  it('keeps n for an image model, and falls back to a prompt before the schema loads', () => {
    expect(exampleBody(info('mock/visual-image-gen', 'image'), null)).toEqual({
      model: 'mock/visual-image-gen',
      prompt: 'a photo of a cat',
      n: 1,
    });
  });
});

describe('buildCurl', () => {
  it('posts to the family endpoint with the example body', () => {
    const curl = buildCurl('https://app.example/api', info('fal/trellis', 'model3d'), trellis);
    expect(curl, 'the gateway’s own address: nothing to fill in but the key').toContain('https://app.example/api/v1/models3d/generations');
    expect(curl).toContain('"reference_images":[{"type":"url","value":"https://example.com/input.png","role":"init"}]');
  });

  it('routes each family to its own endpoint', () => {
    expect(generationEndpoint(info('m', 'image'))).toBe('/v1/images/generations');
    expect(generationEndpoint(info('m', 'video'))).toBe('/v1/videos/generations');
    expect(generationEndpoint(info('m', 'model3d'))).toBe('/v1/models3d/generations');
  });
});

// ─── What the drawer says about the 3D doc / PixelGenie catalog fields ───────

/** Every boolean `ModelCapabilities` flag the API serves (the SDK's generated
 *  type). A flag missing from the drawer's labels is invisible. */
const SERVED_FLAGS = [
  'lossy_only', 'native_pixel_art', 'supports_audio_toggle', 'supports_background_removal', 'supports_expand',
  'supports_first_frame', 'supports_fixed_camera', 'supports_forced_palette', 'supports_image_to_3d',
  'supports_image_to_image', 'supports_image_to_video', 'supports_inpainting', 'supports_keep_uvs',
  'supports_keyframes', 'supports_last_frame', 'supports_layout', 'supports_loop', 'supports_mask_prompt',
  'supports_multiview_to_3d', 'supports_palette', 'supports_pbr', 'supports_placement',
  'supports_preserve_unmasked', 'supports_region_edit', 'supports_rig', 'supports_segmentation',
  'supports_source_model', 'supports_source_video', 'supports_text_to_3d', 'supports_text_to_image',
  'supports_text_to_video', 'supports_texture', 'supports_time_range', 'supports_transparent_background',
  'supports_animation', 'supports_skeleton', 'supports_joint_naming', 'supports_mask_grow',
];

describe('the catalog fields the drawer shows', () => {
  it('labels every boolean capability flag the API serves', () => {
    const all = Object.fromEntries(SERVED_FLAGS.map(f => [f, true]));
    expect(capabilityLabels(all)).toHaveLength(SERVED_FLAGS.length);
  });

  it("states the model's task and the facts that shape a request", () => {
    const facts = catalogFacts(info('mock/keyframe-video', 'video', {
      task: 'generate', max_keyframes: 8, keyframe_timing: 'any_time', duration_values: [2, 4],
      supports_loop: true,
    }));
    expect(facts).toEqual([
      ['Task', 'generate'],
      ['Keyframes', 'up to 8 · any_time'],
      ['Durations', '2 s, 4 s'],
    ]);
    expect(catalogFacts(info('mock/region-image', 'image', {
      task: 'generate', region_input: 'box', mask_convention: 'white_edits', preserves_unmasked: 'pixel_exact',
    }))).toEqual([
      ['Task', 'generate'],
      ['Region input', 'box'],
      ['Mask convention', 'white_edits'],
      ['Unmasked pixels', 'pixel_exact'],
    ]);
  });

  it('says when a model retires and what replaces it', () => {
    const m = { ...info('old/model', 'image', { task: 'generate' }), retires_at: '2026-12-01', replaced_by: 'new/model' } as ModelInfo;
    expect(catalogFacts(m)).toContainEqual(['Ends', `${calendarDay('2026-12-01')}, then new/model`]);
  });
});

describe('what a model needs beside its key', () => {
  const vendor = { settings: [{ key: 's3_output_uri', label: 'Bucket for videos', secret: false, optional: true }] };
  const ray = { ...info('bedrock/ray-2', 'video', { task: 'generate' }), needs_setting: 's3_output_uri' } as ModelInfo;

  it('is said in the words of the form that takes it', () => {
    expect(neededSetting(ray, vendor)).toBe('Bucket for videos');
  });

  it('is said by its name when the vendor is not known, and not at all when the key is enough', () => {
    expect(neededSetting(ray, undefined)).toBe('s3_output_uri');
    expect(neededSetting(info('mock/plain', 'image', { task: 'generate' }), vendor)).toBe('');
  });
});

describe('segmentation and operation models', () => {
  const segment = info('mock/segment-image', 'image', { task: 'segment', segmentation_prompts: ['point', 'box', 'text'] });

  it('sends segmentation to its own endpoint, with an image and a prompt', () => {
    expect(generationEndpoint(segment)).toBe('/v1/images/segmentations');
    expect(exampleBody(segment, null)).toEqual({
      model: 'mock/segment-image', image: EXAMPLE_IMAGE_BASE64, prompts: [{ type: 'point', x: 256, y: 256 }],
    });
  });

  it('names the source an operation reads', () => {
    const rig = info('mock/rig-3d', 'model3d', { task: 'rig' });
    const schema = { params: { source_model: { kind: 'source_model', formats: ['glb'] } }, prompt: { max_length: 0 } } as unknown as ModelSchema;
    expect(exampleBody(rig, schema)).toEqual({ model: 'mock/rig-3d', source_model: { type: 'generation', value: '<generation id>' } });
  });

  it('summarises a structured param in words', () => {
    expect(describeSpec({ kind: 'region', input: 'box', min_window_px: 256 })).toBe('region: a box, in pixels of the input image · at least 256 px');
    expect(describeSpec({ kind: 'time_range', min_window_s: 4, max_window_s: 10 }), 'how much of the clip at least, and at most').toBe('time_range: start_s–end_s · 4 to 10 s');
    expect(describeSpec({ kind: 'time_range', min_window_s: 1 })).toBe('time_range: start_s–end_s · at least 1 s');
    expect(describeSpec({ kind: 'time_range', max_window_s: 5 })).toBe('time_range: start_s–end_s · up to 5 s');
    expect(describeSpec({ kind: 'time_range' })).toBe('time_range: start_s–end_s');
    expect(describeSpec({ kind: 'source_video', formats: ['mp4', 'mov'], min_duration_s: 3, max_duration_s: 30.05 }))
      .toBe('source_video: by generation id, URL or upload · mp4/mov · 3 to 30.05 s');
    expect(describeSpec({ kind: 'source_video', formats: ['mp4'], max_duration_s: 15, max_bytes: 200_000_000 }))
      .toBe('source_video: by generation id, URL or upload · mp4 · up to 15 s · up to 200 MB');
    expect(describeSpec({ kind: 'source_video', formats: ['mp4'], min_duration_s: 4, own_generations_only: true }))
      .toBe('source_video: by generation id, URL or upload · mp4 · at least 4 s · made by the same vendor, with the same key');
    expect(describeSpec({ kind: 'source_model', formats: ['glb', 'fbx'], max_bytes: 52_428_800, max_faces: 300_000, requires_skin: true, requires_texture: true }))
      .toBe('source_model: by generation id, URL or upload · glb/fbx (others are converted) · up to 52.4 MB · up to 300,000 triangles · rigged · textured');
    expect(describeSpec({ kind: 'animation_list', max_items: 5, presets: [{ id: 'mock:idle' }, { id: 'mock:walk' }] }))
      .toBe('animation_list: up to 5 clips · presets mock:idle, mock:walk');
    expect(describeSpec({ kind: 'palette', max_colors: 10 })).toBe('palette: up to 10 colours');
    expect(describeSpec({ kind: 'layout', max_items: 8, kinds: ['object', 'text'] })).toBe('layout: up to 8 boxes · object, text');
  });
});

describe('longPromptPrice', () => {
  const priced = (rules: object[]) =>
    ({ ...info('a/b', 'image'), pricing: { base_cost_usd: 0.05, variable_pricing: rules } }) as ModelInfo;
  const longPrompt = (usd: number) => ({ add_per_item_usd: usd, per_item: 'prompt_tokens_over_1000' });

  it('gives the rate per million tokens, as the vendor does', () => {
    expect(longPromptPrice(priced([{ when: { quality: 'low' }, multiply: 0.5 }, longPrompt(0.000005)])))
      .toBe('+ $5.00 per 1M tokens of the prompt past its first 1,000');
    expect(longPromptPrice(priced([longPrompt(0.000001764)]))).toBe('+ $1.764 per 1M tokens of the prompt past its first 1,000');
    expect(longPromptPrice(priced([longPrompt(0.0000003125)]))).toBe('+ $0.3125 per 1M tokens of the prompt past its first 1,000');
  });

  it('is what is charged here, with what the gateway adds', () => {
    const { pricing } = priced([longPrompt(0.000005)]);
    expect(longPromptPrice({ ...info('a/b', 'image'), pricing: { ...pricing!, markup_percent: 20 } })).toBe('+ $6.00 per 1M tokens of the prompt past its first 1,000');
  });

  it('says nothing of a model whose price no prompt changes', () => {
    expect(longPromptPrice(priced([]))).toBe('');
    expect(longPromptPrice(priced([{ add_per_item_usd: 0.012, per_item: 'references.init' }]))).toBe('');
    expect(longPromptPrice(info('a/b', 'image'))).toBe('');
  });
});
