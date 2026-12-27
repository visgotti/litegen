// PixelLab v2 — native pixel art (PixelGenie L16). The OpenAPI spec the API
// itself serves: every operation is its own endpoint, `POST /v2/{operation}`,
// so the vendor id is the path after the base URL (the body has no `model`
// field). The llms.txt index lists the same endpoints, grouped. Prices are on
// the API page (https://www.pixellab.ai/pixellab-api, "Estimated Price* (USD)"
// by size; https://www.pixellab.ai/pricing is a 404), one card an operation.
// Mapping mirrors litegen-core/src/providers/image/pixellab.rs `Operation`: the
// operations that answer with their image in the same call.
import { openapiExcerpt } from '../extract.mjs';

const MODELS = {
  'pixellab/pixflux': 'create-image-pixflux',
  'pixellab/pixen': 'create-image-pixen',
  'pixellab/bitforge': 'create-image-bitforge',
  'pixellab/inpaint': 'inpaint',
  'pixellab/remove-background': 'remove-background',
  'pixellab/image-to-pixelart': 'image-to-pixelart',
};

const ENDPOINTS = Object.values(MODELS).map((id) => `/${id}`);

// Generating and editing operations: POSTs that are not per-object or
// per-upload sub-resources (those carry a `{…}` path parameter or live under
// uploads/).
const operations = (spec) =>
  Object.entries(spec.paths)
    .filter(([path, ops]) => ops.post && !path.includes('{') && !path.startsWith('/uploads'))
    .map(([path]) => path.slice(1));

/**
 * The API page's cards as { operation: ['size: $price', …] }: a card opens with
 * "POST /v2/ <operation>", and each price follows its size and a colon.
 */
function priceCards(html) {
  const lines = html
    .replace(/<(script|style)[^>]*>[\s\S]*?<\/\1>/g, '')
    .replace(/<[^>]+>/g, '\n')
    .replace(/&amp;/g, '&')
    .split('\n')
    .map((l) => l.replace(/\s+/g, ' ').trim())
    .filter(Boolean);
  const cards = {};
  let card;
  let group = '';
  lines.forEach((line, i) => {
    if (line === 'POST /v2/') {
      card = lines[i + 1];
      cards[card] = [];
      group = '';
    } else if (line === 'With Transparent Background') {
      group = 'transparent ';
    } else if (card && line === ':' && /^\$/.test(lines[i + 1] ?? '')) {
      cards[card].push(`${group}${lines[i - 1]}: ${lines[i + 1]}`);
    }
  });
  if (!cards['create-image-pixflux']?.length) throw new Error('no priced create-image-pixflux card — the API page was restructured');
  return cards;
}

const acknowledge = (reason, ids) => ids.map((id) => ({ id, reason }));

export default {
  provider: 'pixellab',
  models: MODELS,
  sources: [
    {
      key: 'openapi',
      url: 'https://api.pixellab.ai/v2/openapi.json',
      expect: 'json',
      extract: operations,
      snapshot: (spec, _body, { ours }) =>
        openapiExcerpt(spec, { paths: ENDPOINTS, ours }) + ENDPOINTS.map((p) => `${p.slice(1)}: POST /v2${p}`).join('\n') + '\n',
    },
    {
      key: 'prices',
      prices: true,
      index: true,
      url: 'https://www.pixellab.ai/pixellab-api',
      expect: 'html',
      extract: (_text, body) => Object.keys(priceCards(body)),
      snapshot: (_text, body) => {
        const cards = priceCards(body);
        return Object.values(MODELS).map((op) => `## ${op}\n${(cards[op] ?? ['no card']).join('\n')}`).join('\n') + '\n';
      },
    },
  ],
  acknowledged: [
    ...acknowledge('a job (read 2026-12-23): the spec types its finished `last_response` as any object, so the field that holds the image is a guess until a billed run shows it', [
      'create-image-pro-flash', 'create-isometric-tile', 'create-tiles-pro', 'edit-image', 'edit-image-pixen', 'edit-image-pro-flash', 'edit-images-v2',
      'generate-image-v2', 'generate-ui-v2', 'generate-with-style-v2', 'image-to-pixelart-pro', 'image-to-pixelart-pro-flash', 'inpaint-image-pro-flash', 'inpaint-v3',
      'map-objects', 'create-tileset', 'create-tileset-sidescroller', 'tilesets', 'tilesets-sidescroller', 'create-ui-asset', 'create-image-pixflux-background',
    ]),
    ...acknowledge('one call makes a set of facings, frames, characters or objects (read 2026-10-30, PixelGenie L16): litegen has no output for a set of them yet', [
      'animate-character', 'animate-pixminimax', 'animate-with-skeleton', 'animate-with-skeleton-v3', 'animate-with-text', 'animate-with-text-v2', 'animate-with-text-v3',
      'characters/animations', 'create-1-direction-object', 'create-8-direction-object', 'create-character-pro', 'create-character-pro-flash', 'create-character-state',
      'create-character-v3', 'create-character-with-4-directions', 'create-character-with-8-directions', 'create-object-pro-flash', 'edit-animation-v2', 'generate-8-rotations-v2',
      'generate-8-rotations-v3', 'generate-font-pro', 'interpolation-v2', 'lip-sync', 'portrait-character-pro', 'talking-gif', 'transfer-outfit-v2', 'vfx', 'vocal-animation',
    ]),
    ...acknowledge('a utility on finished pixel art or on a prompt, not a generation (read 2026-10-30)', [
      'correct-pixelart', 'enhance-animation-v3-prompt', 'enhance-character-v3-prompt', 'enhance-pixen-prompt', 'estimate-skeleton', 'image-to-text', 'normal-map',
      'reduce-colors', 'resize', 'rotate', 'unzoom',
    ]),
    // 2026-12-23: thirteen new operations.
    ...acknowledge('no US dollar price (read 2026-12-23): priced in subscription generations only (create-texture 10 or 15, create-parallax-background 50 to 90), Tier 1 and up; reported for a decision', [
      'create-texture', 'create-parallax-background',
    ]),
    ...acknowledge('a room layout tool (read 2026-12-23): it needs a list of doors litegen has no field for, takes about four minutes and wants a Tier 1 plan; reported for a decision', ['create-room']),
    ...acknowledge('audio, which no litegen family makes (read 2026-12-23)', ['music', 'music/improve-style', 'music/lyrics', 'sound-effects']),
    ...acknowledge("files the caller's own art in a PixelLab library, or reworks what is stored there; it generates nothing new (read 2026-12-23)", [
      'tiles-pro/import', 'tilesets/import', 'objects/import', 'save-to-asset', 'ui-assets/states', 'estimate-custom-skeleton',
    ]),
  ],
};
