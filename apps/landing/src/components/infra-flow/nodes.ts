/**
 * The infrastructure graph rendered by the "How it works" section.
 *
 * This module is the single source of truth for the diagram's *structure*:
 * which nodes exist, where they sit (as percentages within the stage), and the
 * provider metadata (media kind + model) shown on each provider node.
 *
 * Positions are stored for two layouts — wide (`pos`) and stacked (`posMobile`).
 * The DOM places nodes from these values; the WebGPU renderer then reads the
 * *actual* on-screen rectangles each frame, so the glowing links always follow
 * the labels regardless of which layout (or in-between size) is active.
 *
 * Translatable strings (pill labels, the "Image"/"Video" kind words) live in
 * `messages/<locale>.json`; only stable, non-translatable identifiers and brand
 * names live here.
 */

import { PROVIDER_CAPABILITIES } from './capabilities.generated';

export type NodeRole = 'app' | 'gateway' | 'provider';
export type MediaKind = 'image' | 'video' | 'model3d';

/** Which input packet shapes a provider accepts (drives the streamed glyphs). */
export interface InputVocab {
  text: boolean;
  image: boolean;
  multi: boolean;
}

/** Which output modalities a provider produces (many do more than one). */
export interface OutputModalities {
  image: boolean;
  video: boolean;
  model3d: boolean;
}

/** A position within the stage, expressed in percent (0–100) of width/height. */
export interface Coord {
  x: number;
  y: number;
}

export interface FlowNode {
  id: string;
  role: NodeRole;
  /** Position in the wide / desktop layout. */
  pos: Coord;
  /** Position in the stacked / mobile layout. */
  posMobile: Coord;
  // Provider-only metadata (undefined for app/gateway):
  name?: string;
  /** Short 2-letter mark shown in the node when no logo is available. */
  initial?: string;
  /** Full-colour brand logo filename under public/logos/ (preferred over initial). */
  logo?: string;
  /**
   * Headline modality: the tint of the node's halo. A provider may still
   * *return* other kinds of media; see `outputs`.
   */
  kind?: MediaKind;
  model?: string;
  /** Accepted input packet shapes (provider-only; attached from the registry). */
  inputs?: InputVocab;
  /** Output modalities produced (provider-only; many do both image + video). */
  outputs?: OutputModalities;
}

export const APP_NODE: FlowNode = {
  id: 'app',
  role: 'app',
  pos: { x: 7, y: 50 },
  posMobile: { x: 50, y: 4.7 },
};

export const GATEWAY_NODE: FlowNode = {
  id: 'gateway',
  role: 'gateway',
  pos: { x: 50, y: 50 },
  posMobile: { x: 50, y: 17.3 },
};

/**
 * Every integrated provider, shown as a node in the flow.
 *
 * The diagram is a *hub-and-spoke web*: the gateway sits dead-center, the prompt
 * (app) enters from due-left through a clear corridor, and the providers are
 * *scattered* around the hub at varied radii and angles — deliberately NOT a
 * ring or a grid, so it reads as an organic mesh of services. Requests route
 * *through the middle* and media streams back out along every spoke.
 *
 * A position is the center of a node's label, in percent of the stage. In the
 * wide layout (`pos`) no label covers another, the gateway's card or the corridor;
 * the stacked one (`posMobile`, <=920px) has rows of three, each a little off its
 * neighbours'. scripts/derive-capabilities.test.mjs holds both to that, from the
 * narrowest stage to the widest, and the list to the catalog. The renderer reads
 * each node's live on-screen rect, so the spokes follow wherever a node lands.
 *
 * `kind` is the headline modality and tints the halo; the tags on the node and
 * the media that streams back come from `outputs` (attached below). The order of
 * the array is irrelevant to the layout.
 */
const PROVIDER_NODES_RAW: FlowNode[] = [
  { id: 'openai', role: 'provider', name: 'OpenAI', initial: 'OA', logo: 'openai.png', kind: 'image', pos: { x: 60.7, y: 88 }, posMobile: { x: 15.4, y: 31.8 } },
  { id: 'replicate', role: 'provider', name: 'Replicate', initial: 'Re', logo: 'replicate.png', kind: 'image', pos: { x: 56.6, y: 25.6 }, posMobile: { x: 50.8, y: 39.5 } },
  { id: 'bfl', role: 'provider', name: 'BFL', initial: 'BF', logo: 'black-forest-labs.png', kind: 'image', pos: { x: 48.1, y: 89.1 }, posMobile: { x: 86.4, y: 38.7 } },
  { id: 'ideogram', role: 'provider', name: 'Ideogram', initial: 'Id', logo: 'ideogram.svg', kind: 'image', pos: { x: 19.6, y: 70.5 }, posMobile: { x: 13.5, y: 47.6 } },
  { id: 'recraft', role: 'provider', name: 'Recraft', initial: 'Rc', logo: 'recraft.png', kind: 'image', pos: { x: 88.2, y: 70 }, posMobile: { x: 50.8, y: 31.2 } },
  { id: 'leonardo', role: 'provider', name: 'Leonardo', initial: 'Le', logo: 'leonardo-ai.png', kind: 'image', pos: { x: 92.1, y: 48.6 }, posMobile: { x: 49.9, y: 47 } },
  { id: 'google', role: 'provider', name: 'Google', initial: 'Go', logo: 'google.png', kind: 'image', pos: { x: 54.9, y: 11.4 }, posMobile: { x: 85.9, y: 32 } },
  { id: 'fal', role: 'provider', name: 'Fal', initial: 'Fa', logo: 'fal.png', kind: 'image', pos: { x: 34.5, y: 12.2 }, posMobile: { x: 14.3, y: 80.8 } },
  { id: 'runway', role: 'provider', name: 'Runway', initial: 'Rw', logo: 'runway.png', kind: 'video', pos: { x: 77.8, y: 39.8 }, posMobile: { x: 51.3, y: 80.2 } },
  { id: 'luma', role: 'provider', name: 'Luma', initial: 'Lu', logo: 'luma.png', kind: 'video', pos: { x: 76, y: 21.7 }, posMobile: { x: 86.4, y: 47.8 } },
  { id: 'kling', role: 'provider', name: 'Kling', initial: 'Kl', logo: 'kling.png', kind: 'video', pos: { x: 24.3, y: 85.9 }, posMobile: { x: 15.5, y: 55.4 } },
  { id: 'minimax', role: 'provider', name: 'MiniMax', initial: 'MM', logo: 'minimax.png', kind: 'video', pos: { x: 12.5, y: 86.1 }, posMobile: { x: 51.3, y: 56 } },
  { id: 'bytedance', role: 'provider', name: 'ByteDance', initial: 'BD', logo: 'bytedance.svg', kind: 'video', pos: { x: 61, y: 73 }, posMobile: { x: 83.8, y: 55.2 } },
  { id: 'hunyuan', role: 'provider', name: 'Hunyuan', initial: 'Hy', kind: 'video', pos: { x: 76.4, y: 72.9 }, posMobile: { x: 48.4, y: 71.8 } },
  { id: 'vidu', role: 'provider', name: 'Vidu', initial: 'Vd', logo: 'vidu.png', kind: 'video', pos: { x: 90, y: 25.3 }, posMobile: { x: 14.9, y: 64.1 } },
  { id: 'pixverse', role: 'provider', name: 'PixVerse', initial: 'Px', logo: 'pixverse.png', kind: 'video', pos: { x: 77, y: 56.9 }, posMobile: { x: 84.1, y: 71 } },
  { id: 'alibaba', role: 'provider', name: 'Alibaba', initial: 'Al', kind: 'video', pos: { x: 9.5, y: 28.6 }, posMobile: { x: 49.2, y: 63.5 } },
  { id: 'bedrock', role: 'provider', name: 'Bedrock', initial: 'Be', logo: 'amazon-bedrock.png', kind: 'image', pos: { x: 44.3, y: 27.9 }, posMobile: { x: 85.1, y: 64.3 } },
  { id: 'meshy', role: 'provider', name: 'Meshy', initial: 'Ms', kind: 'model3d', pos: { x: 7.6, y: 67.3 }, posMobile: { x: 85.9, y: 79.5 } },
  { id: 'pixellab', role: 'provider', name: 'PixelLab', initial: 'PL', kind: 'image', pos: { x: 21.6, y: 8.5 }, posMobile: { x: 16.4, y: 38.2 } },
  { id: 'tokenhub', role: 'provider', name: 'TokenHub', initial: 'TH', kind: 'video', pos: { x: 91.2, y: 89.5 }, posMobile: { x: 30.9, y: 89.9 } },
  { id: 'tripo', role: 'provider', name: 'Tripo', initial: 'Tr', kind: 'model3d', pos: { x: 79, y: 87.3 }, posMobile: { x: 69, y: 89.8 } },
  { id: 'xai', role: 'provider', name: 'xAI', initial: 'xA', kind: 'image', pos: { x: 36.1, y: 80.5 }, posMobile: { x: 15.2, y: 72 } },
];

/**
 * From where on, in percent of the stage, a node's list of models opens another
 * way than down and centred under it: above it (`up`), or from its left (`start`)
 * or right (`end`) edge. The list is 190px wide and up to 320px high, and the
 * stage cuts off what leaves it.
 */
export const PANEL_TURNS = { wide: { up: 56, start: 12, end: 88 }, stacked: { up: 70, start: 34, end: 66 } } as const;

/** Where the list of a node at `pos` opens in a layout. */
export function panelPlace({ x, y }: Coord, layout: keyof typeof PANEL_TURNS): { side: 'up' | 'down'; align: 'start' | 'center' | 'end' } {
  const turns = PANEL_TURNS[layout];
  return { side: y > turns.up ? 'up' : 'down', align: x < turns.start ? 'start' : x > turns.end ? 'end' : 'center' };
}

/** Safe default for any provider missing from the generated snapshot. */
function vocabFor(id: string): InputVocab {
  return PROVIDER_CAPABILITIES[id]?.inputs ?? { text: true, image: true, multi: false };
}

/**
 * Output modalities for a provider. Falls back to the node's headline `kind`
 * when the provider is missing from the generated snapshot, so a spoke always
 * returns at least its own modality.
 */
function outputsFor(id: string, kind: MediaKind | undefined): OutputModalities {
  return PROVIDER_CAPABILITIES[id]?.outputs ?? { image: kind === 'image', video: kind === 'video', model3d: kind === 'model3d' };
}

/** Provider nodes with input vocabulary + output modalities attached from the registry. */
export const PROVIDER_NODES: FlowNode[] = PROVIDER_NODES_RAW.map((n) => ({
  ...n,
  inputs: vocabFor(n.id),
  outputs: outputsFor(n.id, n.kind),
}));

/** Render order MUST be app, gateway, providers — the shader relies on it. */
export const ALL_NODES: FlowNode[] = [APP_NODE, GATEWAY_NODE, ...PROVIDER_NODES];

/**
 * Capabilities shown as pills inside the gateway card. These are message keys
 * under `howItWorks.pills`; the gateway card resolves them to localized labels.
 */
// A curated six — the proxy value (routing / fallback / cost) plus what sets
// LiteGen apart from a text-LLM proxy: per-model capability *schemas*, key
// management, and completion *webhooks* for long-running video jobs. All are
// real (see README); rate-limiting and logging exist too but are left off the
// card to keep it from reading as a generic wall of proxy buzzwords.
export const GATEWAY_PILLS = [
  'routing',
  'fallback',
  'cost',
  'schemas',
  'keys',
  'webhooks',
] as const;

export type GatewayPill = (typeof GATEWAY_PILLS)[number];

/**
 * Pack a node's input vocabulary into the 3-bit mask the shader reads:
 * text = 1, image = 2, multi = 4. Returns 0 for nodes without a vocab
 * (app / gateway), which the shader treats as "text only".
 */
export function inputsMask(node: FlowNode): number {
  const v = node.inputs;
  if (!v) return 0;
  return (v.text ? 1 : 0) | (v.image ? 2 : 0) | (v.multi ? 4 : 0);
}

/**
 * Pack a node's output modalities into the 3-bit mask the shader reads to vary
 * the returning media tile: image = 1, video = 2, 3D = 4 (a provider of several
 * alternates them). 0 for app/gateway, which send nothing back.
 */
export function outputsMask(node: FlowNode): number {
  const o = node.outputs;
  if (!o) return 0;
  return (o.image ? 1 : 0) | (o.video ? 2 : 0) | (o.model3d ? 4 : 0);
}
