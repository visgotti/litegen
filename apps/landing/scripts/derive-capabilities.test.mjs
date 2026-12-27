import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  capabilitiesFromCatalog,
  deriveCapabilities,
  modelInfoFromCatalog,
  renderGeneratedTs,
} from './derive-capabilities.mjs';
import { MODELS_DIR, readCatalog } from './catalog.mjs';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const shipped = () => capabilitiesFromCatalog(readCatalog(MODELS_DIR));

test('text-only model yields text vocab, image output', () => {
  const caps = deriveCapabilities([
    { provider: 'recraft', media_type: 'image', capabilities: { supports_text_to_image: true, supports_image_to_image: false, max_images: 1 } },
  ]);
  assert.deepEqual(caps.recraft.inputs, { text: true, image: false, multi: false });
  assert.deepEqual(caps.recraft.outputs, { image: true, video: false, model3d: false });
});

test('single-ref model yields text+image', () => {
  const caps = deriveCapabilities([
    { provider: 'bfl', media_type: 'image', capabilities: { supports_text_to_image: true, supports_image_to_image: true, max_images: 1 } },
  ]);
  assert.deepEqual(caps.bfl.inputs, { text: true, image: true, multi: false });
});

test('multi-image model sets multi and implies image', () => {
  const caps = deriveCapabilities([
    { provider: 'bytedance', media_type: 'image', capabilities: { supports_text_to_image: true, supports_image_to_image: true, max_images: 6 } },
  ]);
  assert.deepEqual(caps.bytedance.inputs, { text: true, image: true, multi: true });
});

test('union is taken across a provider\'s models; a provider with image + video models outputs both', () => {
  const caps = deriveCapabilities([
    { provider: 'luma', media_type: 'image', capabilities: { supports_text_to_image: true, supports_image_to_image: true, max_images: 4 } },
    { provider: 'luma', media_type: 'video', capabilities: { supports_text_to_video: true, supports_image_to_video: true, supports_first_frame: true, supports_last_frame: true, max_images: 2 } },
  ]);
  assert.deepEqual(caps.luma.inputs, { text: true, image: true, multi: true });
  assert.deepEqual(caps.luma.outputs, { image: true, video: true, model3d: false });
});

test('a video-only provider outputs video, not image', () => {
  const caps = deriveCapabilities([
    { provider: 'pixverse', media_type: 'video', capabilities: { supports_text_to_video: true, supports_image_to_video: true, max_images: 1 } },
  ]);
  assert.deepEqual(caps.pixverse.outputs, { image: false, video: true, model3d: false });
});

test('a model3d model sets the model3d output flag and text vocab', () => {
  const caps = deriveCapabilities([
    { provider: 'mock', media_type: 'model3d', capabilities: { supports_text_to_3d: true, supports_image_to_3d: true, max_images: 1 } },
  ]);
  assert.deepEqual(caps.mock.outputs, { image: false, video: false, model3d: true });
  assert.equal(caps.mock.inputs.text, true);
});

test('union across image, video, and model3d models yields all three outputs', () => {
  const caps = deriveCapabilities([
    { provider: 'mock', media_type: 'image', capabilities: { supports_text_to_image: true, max_images: 1 } },
    { provider: 'mock', media_type: 'video', capabilities: { supports_text_to_video: true, max_images: 1 } },
    { provider: 'mock', media_type: 'model3d', capabilities: { supports_text_to_3d: true, max_images: 1 } },
  ]);
  assert.deepEqual(caps.mock.outputs, { image: true, video: true, model3d: true });
});

test('first_frame counts as an accepted reference image', () => {
  const caps = deriveCapabilities([
    { provider: 'leonardo', media_type: 'video', capabilities: { supports_image_to_video: true, supports_first_frame: true, max_images: 1 } },
  ]);
  assert.equal(caps.leonardo.inputs.image, true);
});

test('a vocab is never empty (defaults to text)', () => {
  const caps = deriveCapabilities([
    { provider: 'weird', media_type: 'image', capabilities: { max_images: 1 } },
  ]);
  assert.equal(caps.weird.inputs.text, true);
});

test('a catalog row reads the way the gateway projects it', () => {
  const info = modelInfoFromCatalog({
    id: 'p/clip',
    provider: 'p',
    media_type: 'video',
    capabilities: { text_to_video: true, image_to_video: true },
    ref_inputs: { max_total: 3, roles: { first_frame: {}, last_frame: {} } },
  });
  assert.equal(info.provider, 'p');
  assert.equal(info.media_type, 'video');
  assert.deepEqual(info.capabilities, {
    supports_text_to_image: false,
    supports_image_to_image: false,
    supports_inpainting: false,
    supports_text_to_video: true,
    supports_image_to_video: true,
    supports_first_frame: true,
    supports_last_frame: true,
    supports_text_to_3d: false,
    supports_image_to_3d: false,
    supports_multiview_to_3d: false,
    supports_background_removal: false,
    supports_segmentation: false,
    supports_source_model: false,
    supports_source_video: false,
    max_images: 3,
  });
});

test('a row without ref_inputs takes one image; a mask role means inpainting', () => {
  assert.equal(modelInfoFromCatalog({ provider: 'p', media_type: 'image', capabilities: {} }).capabilities.max_images, 1);
  const edit = modelInfoFromCatalog({ provider: 'p', media_type: 'image', ref_inputs: { max_total: 2, roles: { init: {}, mask: {} } } });
  assert.equal(edit.capabilities.supports_inpainting, true);
});

test('the catalog derivation leaves the mock provider out', () => {
  const caps = capabilitiesFromCatalog([
    { provider: 'mock', media_type: 'image', capabilities: { text_to_image: true } },
    { provider: 'p', media_type: 'model3d', capabilities: { image_to_3d: true }, ref_inputs: { max_total: 1, roles: { init: {} } } },
  ]);
  assert.deepEqual(Object.keys(caps), ['p']);
  assert.deepEqual(caps.p.outputs, { image: false, video: false, model3d: true });
});

test("the committed snapshot is the shipped catalog's derivation", () => {
  const have = readFileSync(join(ROOT, 'src/components/infra-flow/capabilities.generated.ts'), 'utf8');
  assert.equal(have, renderGeneratedTs(shipped()), 'stale: run `npm run sync-capabilities`');
});

test('the site lists every catalogued provider, and only those', () => {
  const brands = JSON.parse(readFileSync(join(ROOT, 'src/config/providers.json'), 'utf8'));
  assert.deepEqual(brands.map((b) => b.id).sort(), Object.keys(shipped()).sort());
});

/** The diagram's provider nodes, as nodes.ts writes them: id and position in each layout. */
function diagramNodes() {
  const src = readFileSync(join(ROOT, 'src/components/infra-flow/nodes.ts'), 'utf8');
  const place = String.raw`\{ x: ([\d.]+), y: ([\d.]+) \}`;
  return [...src.matchAll(new RegExp(String.raw`\{ id: '([a-z0-9-]+)', role: 'provider'.*?pos: ${place}, posMobile: ${place}`, 'g'))].map(([, id, ...at]) => {
    const [x, y, mx, my] = at.map(Number);
    return { id, wide: { x, y }, stacked: { x: mx, y: my } };
  });
}

test('the diagram has a node for every catalogued provider, and room for each in the shaders', () => {
  const nodes = diagramNodes();
  assert.deepEqual(nodes.map((n) => n.id).sort(), Object.keys(shipped()).sort());
  const flow = (file) => readFileSync(join(ROOT, 'src/components/infra-flow', file), 'utf8');
  const [, most] = /MAX_NODES = (\d+);/.exec(flow('types.ts'));
  assert.ok(nodes.length + 2 <= Number(most), `the app, the gateway and ${nodes.length} providers in ${most} places`);
  const sizes = [...flow('shader.ts').matchAll(/array<vec4<f32>, (\d+)>/g), ...flow('shader-glsl.ts').matchAll(/vec4 (?:geom|nodeMeta|nodeFlags)\[(\d+)\]/g)].map((m) => m[1]);
  assert.deepEqual(sizes, Array(6).fill(most), 'both shaders hold as many');
});

test("no label of the diagram covers another, a card or the prompt's way in, or leaves the stage, and no list of models does, at any width", () => {
  const caps = shipped();
  // From where on a node's list opens another way (nodes.ts).
  const [, turnsOf] = /PANEL_TURNS = (\{.*?\}) as const;/.exec(readFileSync(join(ROOT, 'src/components/infra-flow/nodes.ts'), 'utf8'));
  const turns = JSON.parse(turnsOf.replace(/(\w+):/g, '"$1":'));
  const css = readFileSync(join(ROOT, 'src/components/InfraFlow.module.css'), 'utf8');
  const [, listWidth, listHeight] = /\.panel \{[^}]*?\n  width: (\d+)px;[^}]*?\n  max-height: (\d+)px;/s.exec(css).map(Number);
  // The app's mark, the gateway's card, and between them the corridor.
  const cards = {
    wide: (w, h) => [
      { id: 'the app', x: 0.07 * w, y: h / 2, w: 104, h: 104 },
      { id: 'the gateway', x: w / 2, y: h / 2, w: 330, h: 207 },
      { id: 'the corridor', x: (0.07 * w + w / 2 - 165) / 2, y: h / 2, w: w / 2 - 165 - 0.07 * w, h: 24 },
    ],
    stacked: (w, h) => [
      { id: 'the app', x: w / 2, y: 0.047 * h, w: 104, h: 104 },
      { id: 'the gateway', x: w / 2, y: 0.173 * h, w: Math.min(330, 0.96 * w), h: 222 },
    ],
  };
  const box = ({ id, x, y, w, h }) => ({ id, left: x - w / 2, right: x + w / 2, top: y - h / 2, bottom: y + h / 2 });
  // A label as it is drawn: the mark, the name, and the tags, which wrap.
  const label = (id, stacked) => {
    const tags = Object.values(caps[id].outputs).filter(Boolean).length;
    return stacked ? { w: 64, h: 59 + 22 * tags } : { w: 86, h: 65 + 22 * Math.min(tags, 2) };
  };
  for (const [layout, stages] of Object.entries({ wide: [[872, 820], [976, 820], [1072, 940], [1180, 940]], stacked: [[272, 1500], [342, 1500], [560, 1500], [870, 1500]] })) {
    for (const [width, height] of stages) {
      const boxes = diagramNodes().map((n) => {
        const [x, y] = [(n[layout].x / 100) * width, (n[layout].y / 100) * height];
        return box({ id: n.id, x, y, ...label(n.id, layout === 'stacked') });
      });
      const inside = (b) => b.left >= 0 && b.right <= width && b.top >= 0 && b.bottom <= height;
      const lists = diagramNodes().map((n, i) => {
        const [{ x, y }, at, node] = [n[layout], turns[layout], boxes[i]];
        const w = layout === 'stacked' ? Math.min(listWidth, 0.46 * (width + 48)) : listWidth;
        const left = x < at.start ? node.left : x > at.end ? node.right - w : (node.left + node.right - w) / 2;
        const top = y > at.up ? node.top - 10 - listHeight : node.bottom + 10;
        return { id: `${n.id}'s models`, left, right: left + w, top, bottom: top + listHeight };
      });
      for (const b of [...boxes, ...lists]) assert.ok(inside(b), `${layout} at ${width}: ${b.id} ${b.id.endsWith('models') ? 'leave' : 'leaves'} the stage`);
      const drawn = [...boxes, ...cards[layout](width, height).map(box)];
      for (const [i, a] of boxes.entries()) {
        for (const b of drawn.slice(i + 1)) {
          const over = Math.min(a.right, b.right) > Math.max(a.left, b.left) && Math.min(a.bottom, b.bottom) > Math.max(a.top, b.top);
          assert.ok(!over, `${layout} at ${width}: ${a.id} and ${b.id}`);
        }
      }
    }
  }
});

// ─── 3D, background removal, segmentation and sources (D4) ───────────────────

test('a catalog row projects the 3D, background-removal, segmentation and source flags the way GET /v1/models does', () => {
  const caps = (row) => modelInfoFromCatalog({ provider: 'p', capabilities: {}, ...row }).capabilities;
  assert.equal(caps({ media_type: 'model3d', task: 'rig', params: { source_model: { kind: 'source_model', formats: ['glb'] } } }).supports_source_model, true);
  assert.equal(caps({ media_type: 'video', task: 'extend', params: { source_video: { kind: 'source_video', formats: ['mp4'] } } }).supports_source_video, true);
  assert.equal(caps({ media_type: 'model3d', capabilities: { image_to_3d: true } }).supports_image_to_3d, true);
  assert.equal(caps({ media_type: 'model3d', capabilities: { multiview_to_3d: true } }).supports_multiview_to_3d, true);
  assert.equal(caps({ media_type: 'image', capabilities: { background_removal: true } }).supports_background_removal, true);
  assert.equal(
    caps({ media_type: 'image', task: 'segment', params: { prompts: { kind: 'segmentation_prompts', types: ['point'], max_items: 1, max_masks: 1 } } }).supports_segmentation,
    true,
  );
  // By name and kind, as mod.rs reads them: a source param under another name, or
  // segmentation prompts on a model whose task is not segment, project nothing.
  assert.equal(caps({ media_type: 'model3d', params: { mesh: { kind: 'source_model' } } }).supports_source_model, false);
  assert.equal(caps({ media_type: 'model3d', params: { source_model: { kind: 'string' } } }).supports_source_model, false);
  assert.equal(caps({ media_type: 'image', task: 'generate', params: { prompts: { kind: 'segmentation_prompts' } } }).supports_segmentation, false);
});

test('an image-to-3D model, a multiview model, a background remover and a segmenter accept an image', () => {
  for (const flag of ['supports_image_to_3d', 'supports_multiview_to_3d', 'supports_background_removal', 'supports_segmentation']) {
    const caps = deriveCapabilities([{ provider: 'p', media_type: 'model3d', capabilities: { [flag]: true, max_images: 1 } }]);
    assert.deepEqual(caps.p.inputs, { text: false, image: true, multi: false }, flag);
  }
});

test('a provider that only works on a source takes a source, not text (the never-empty rule is for providers with no source)', () => {
  const caps = deriveCapabilities([{ provider: 'm', media_type: 'model3d', capabilities: { supports_source_model: true, max_images: 1 } }]);
  assert.deepEqual(caps.m.inputs, { text: false, image: false, multi: false });
  assert.equal(caps.m.source, true);
  assert.equal(deriveCapabilities([{ provider: 'v', media_type: 'video', capabilities: { supports_source_video: true, max_images: 1 } }]).v.source, true);
  // A provider with no source still never has an empty vocabulary.
  const plain = deriveCapabilities([{ provider: 'w', media_type: 'image', capabilities: { max_images: 1 } }]).w;
  assert.equal(plain.source, false);
  assert.equal(plain.inputs.text, true);
  // Through the shipped catalog: Meshy makes meshes from text and images, and its operations take a source mesh.
  const meshy = shipped().meshy;
  assert.deepEqual(meshy.inputs, { text: true, image: true, multi: true });
  assert.equal(meshy.source, true);
});
