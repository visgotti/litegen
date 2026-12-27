// xAI (Grok Imagine), direct. The docs moved from docs.x.ai to docs.grok.com and
// the API's default name from api.x.ai to api.grok.com on 2026-12-18; both old
// names still answer. Every docs page has a .md twin.
//  - models: the image and video models, each with its prices, from a script
//    every docs page carries (`globalThis.__XAI_PUBLIC_MODELS__`), one entry a
//    model and region. The .md twins show only each model's lowest price.
//  - openapi: index: the request schemas of the five calls the adapters make,
//    and every image and video endpoint, so a new one shows up. `model` is a
//    free string there, so the rows are pinned to it (`typingsFrom`); it lacks
//    `quality`, `last_frame` and `generate_audio`, which only the guides have.
//  - video-table: the video overview's table of what each model takes.
//  - video-limits: the reference-to-video guide's limits: how many images,
//    voices and keyframes, how long, and how far apart.
//  - video-editing, video-extension: each guide's table of what the clip it is
//    given may be, and what it makes of it.
//  - release-notes: index: the entries about Grok Imagine.
//  - guides: index: the docs index's pages about images and video.
// Mapping mirrors `vendor_model` in litegen-core/src/providers/image/xai.rs
// (strip `xai/`), and `clip_endpoint` in video/xai.rs: one model edits and
// extends.
import { openapiExcerpt } from '../extract.mjs';

const MODELS = {
  'xai/grok-imagine-image-2.0': 'grok-imagine-image-2.0',
  'xai/grok-imagine-image': 'grok-imagine-image',
  'xai/grok-imagine-video-1.5': 'grok-imagine-video-1.5',
  'xai/grok-imagine-video-1.5-lite': 'grok-imagine-video-1.5-lite',
  'xai/grok-imagine-video': 'grok-imagine-video',
  'xai/grok-imagine-edit-video': 'grok-imagine-video',
  'xai/grok-imagine-extend-video': 'grok-imagine-video',
};

const ENDPOINTS = ['/v1/images/generations', '/v1/images/edits', '/v1/videos/generations', '/v1/videos/edits', '/v1/videos/extensions'];

/** The guide a clip row's limits come from, by row. */
const GUIDES = { 'xai/grok-imagine-edit-video': 'video-editing', 'xai/grok-imagine-extend-video': 'video-extension' };

/** Every image and video model of every region, from the page's own code. */
function mediaModels(html) {
  const list = html.match(/globalThis\.__XAI_PUBLIC_MODELS__=(\{.*?\});?<\/script>/s);
  if (!list) throw new Error('the page carries no model list (__XAI_PUBLIC_MODELS__) — the docs were restructured');
  const models = JSON.parse(list[1]).clusterConfigs.flatMap((region) => [...(region.imageGenerationModels ?? []), ...(region.videoGenerationModels ?? [])]);
  if (!models.length) throw new Error("the page's model list has no image or video model — it was restructured");
  return models;
}

// "One USD cent equals 100,000,000 ticks".
const usd = (ticks) => `$${Number(ticks) / 1e10}`;
/** IMAGE_RESOLUTION_1P5K → 1.5K, VIDEO_RESOLUTION_480P → 480P. */
const size = (resolution) => resolution.replace(/^(IMAGE|VIDEO)_RESOLUTION_/, '').replace(/(\d)P(\d)/, '$1.$2');
/** pricePerInputVideoSecond → input video second. */
const priced = (key) => key.replace('pricePer', '').replace(/(?!^)([A-Z])/g, ' $1').toLowerCase();

const describe = (m) =>
  [
    m.name,
    m.aliases?.length && `  also named ${m.aliases.join(', ')}`,
    `  reads ${(m.inputModalities ?? []).join(', ')}`,
    ...(m.resolutionPricing ?? []).map((tier) => {
      const [key, ticks] = Object.entries(tier).find(([k]) => k.startsWith('pricePer')) ?? ['pricePerNothing', NaN];
      return `  ${[size(tier.resolution), tier.quality].filter(Boolean).join(' ')}: ${usd(ticks)} per ${priced(key)}`;
    }),
    ...Object.keys(m).filter((k) => k.startsWith('pricePer')).map((k) => `  ${priced(k)}: ${usd(m[k])}`),
    m.supportedQualities && `  quality: ${m.supportedQualities.join(', ')} (default ${m.defaultQuality})`,
  ]
    .filter(Boolean)
    .join('\n');

/** A page's tables as lists of rows, code blocks and the |---| lines left out, links as their text. */
const tables = (md) =>
  md
    .replace(/^```[\s\S]*?^```[ \t]*$/gm, '')
    .split(/\n(?!\|)/)
    .map((block) => block.split('\n').filter((l) => l.startsWith('|') && !/^\|[\s|:-]+\|$/.test(l)).map((l) => l.replace(/\[([^\]]*)\]\([^)]*\)/g, '$1').trim()))
    .filter((rows) => rows.length > 1);

function capabilityTable(md) {
  const [, section] = md.split(/^## Capabilities and specifications$/m);
  const [table] = section ? tables(section) : [];
  if (!table) throw new Error('no table under "Capabilities and specifications" — the video overview was restructured');
  return table;
}

/** The release notes' entries about Grok Imagine, newest first: { title, text }. */
function imagineNotes(md) {
  let month = '';
  return md.split(/^(?=#{2,3} )/m).flatMap((part) => {
    const [, level, title] = part.match(/^(#{2,3}) (.+)$/m) ?? [];
    if (level === '##') month = title;
    if (level !== '###' || !/imagine|image (and|&) video|(image|video) generation/i.test(part)) return [];
    const text = part.split('\n').slice(1).join('\n').replace(/\[([^\]]*)\]\([^)]*\)/g, '$1').replace(/\n{2,}/g, '\n').trim();
    return [{ title: `${month}: ${title}`, text }];
  });
}

/** The docs index's pages about images and video, as "title: path". */
const mediaPages = (index) =>
  [...index.matchAll(/^- \[([^\]]+)\]\(https:\/\/docs\.[^/]+(\/[^)]+)\)/gm)]
    .filter(([, title, path]) => /^\/developers\//.test(path) && /\b(images?|videos?|imagine)\b/i.test(`${title} ${path}`))
    .map(([, title, path]) => `${title}: ${path}`)
    .sort();

const mediaEndpoints = (spec) =>
  Object.entries(spec.paths)
    .filter(([path]) => /^\/v1\/(images|videos)\//.test(path))
    .flatMap(([path, ops]) => Object.keys(ops).map((method) => `${method.toUpperCase()} ${path}`));

export default {
  provider: 'xai',
  models: MODELS,
  typingsFrom: Object.fromEntries(Object.entries(MODELS).map(([row, id]) => [row, id.includes('video') ? ['openapi', GUIDES[row] ?? 'video-table'] : ['openapi']])),
  sources: [
    {
      key: 'models',
      prices: true,
      typings: false,
      url: 'https://docs.grok.com/developers/models',
      expect: 'html',
      extract: (_html, body) => mediaModels(body).map((m) => m.name),
      snapshot: (_html, body) => [...new Set(mediaModels(body).map(describe))].sort().join('\n\n') + '\n',
    },
    {
      key: 'openapi',
      index: true,
      typings: true,
      url: 'https://docs.grok.com/openapi.json',
      expect: 'json',
      extract: mediaEndpoints,
      snapshot: (spec, _body, { ours }) => mediaEndpoints(spec).join('\n') + '\n\n' + openapiExcerpt(spec, { paths: ENDPOINTS, ours }),
    },
    {
      key: 'video-table',
      url: 'https://docs.grok.com/developers/model-capabilities/video/overview.md',
      expect: 'text',
      extract: (md) => [...capabilityTable(md)[0].matchAll(/`([^`]+)`/g)].map((m) => m[1]),
      snapshot: (md) => capabilityTable(md).join('\n') + '\n',
    },
    {
      key: 'video-limits',
      url: 'https://docs.grok.com/developers/model-capabilities/video/reference-to-video.md',
      expect: 'text',
      extract: /`(grok-imagine-[a-z0-9.-]+)`/g,
      snapshot: (md) =>
        tables(md)
          .filter(([header]) => !/SDK/.test(header))
          .map((rows) => rows.join('\n'))
          .join('\n\n') + '\n',
    },
    ...['editing', 'extension'].map((guide) => ({
      key: `video-${guide}`,
      url: `https://docs.grok.com/developers/model-capabilities/video/${guide}.md`,
      expect: 'text',
      extract: /`(grok-imagine-[a-z0-9.-]+)`/g,
      snapshot: (md) => {
        const [table] = tables(md).filter(([header]) => /Requirement/.test(header));
        if (!table) throw new Error(`no requirements table: the ${guide} guide was restructured`);
        return table.join('\n') + '\n';
      },
    })),
    {
      key: 'release-notes',
      index: true,
      url: 'https://docs.grok.com/developers/release-notes.md',
      expect: 'text',
      extract: (md) => imagineNotes(md).map((note) => note.title),
      snapshot: (md) =>
        imagineNotes(md)
          .map((note) => `${note.title}\n${note.text}`)
          .join('\n\n') + '\n',
    },
    {
      key: 'guides',
      index: true,
      url: 'https://docs.grok.com/llms.txt',
      expect: 'text',
      extract: mediaPages,
      snapshot: (index) => mediaPages(index).join('\n') + '\n',
    },
  ],
};
