// MiniMax — Mintlify docs: every API page has a `.md` twin that embeds the
// endpoint's OpenAPI spec as a ```yaml block, and llms.txt indexes the pages.
// Mapping mirrors litegen-core/src/providers/{image,video}/minimax.rs (strip `minimax/`).
// The adapters call POST /v1/image_generation (image-01 and image-01-live:
// text-to-image, and image-to-image via subject_reference), POST
// /v1/images/generations and /v1/images/edits (MiniMax-H3-Image), POST
// /v1/video_generation (Hailuo and the legacy 01 series: one page per mode) and
// POST /v2/video_generation (the MiniMax-H3 family, the V2 API; the adapter
// routes only those ids there).
// Every page is read the same way: ids from its embedded spec's request
// `model` enum — the values that endpoint accepts, whatever their spelling —
// and the snapshot is that spec with prose keys pruned. The pay-as-you-go page
// holds every price: its Video and Image tables are the `pricing` snapshot.
import { htmlTableRows, markdownExcerpt, openapiModelIds, parseYaml, yamlPrune } from '../extract.mjs';

const DOCS = 'https://platform.minimax.io/docs/api-reference';
const page = (key, slug, path) => ({
  key,
  url: `${DOCS}/${slug}.md`,
  expect: 'text',
  extract: (_md, body) => openapiModelIds(parseYaml(markdownExcerpt(body, { lang: 'yaml' })), { paths: [path] }),
  snapshot: (_md, body) => yamlPrune(markdownExcerpt(body, { lang: 'yaml' })),
});

/**
 * The price page's Video and Image sections: each table row beside its model,
 * and the notes on what is free. A table without a price (the tasks a model
 * runs) is left out.
 */
function priceLines(md) {
  const text = md.replace(/^> ?/gm, '').replace(/\*\*/g, '').replace(/\\\$/g, '$');
  const sections = text.split(/^(?=## )/m).filter((s) => /^## (?:Video|Image)\s*$/.test(s.split('\n', 1)[0]));
  const lines = sections.flatMap((section) =>
    section
      .replace(/<table>[\s\S]*?<\/table>/g, (table) => (table.includes('$') ? htmlTableRows(table).map((r) => `| ${r.join(' | ')} |`).join('\n') : ''))
      .split('\n')
      .map((l) => l.trim())
      .filter((l) => /^(?:#{2,3} |\* |Model: )/.test(l) || (l.startsWith('| ') && (l.includes('$') || /^\| (?:Model|Task) \| (?:Output|Input)/.test(l)))),
  );
  if (sections.length !== 2 || !lines.some((l) => /^\| .*\$\d/.test(l))) throw new Error('no Video and Image price tables — the price page was restructured');
  return lines;
}

export default {
  provider: 'minimax',
  models: {
    'minimax/image-01': 'image-01',
    'minimax/image-01-live': 'image-01-live',
    'minimax/MiniMax-H3-Image': 'MiniMax-H3-Image',
    'minimax/MiniMax-H3-Image-Highspeed': 'MiniMax-H3-Image-Highspeed',
    'minimax/MiniMax-Hailuo-02': 'MiniMax-Hailuo-02',
    'minimax/MiniMax-Hailuo-2.3': 'MiniMax-Hailuo-2.3',
    'minimax/MiniMax-Hailuo-2.3-Fast': 'MiniMax-Hailuo-2.3-Fast',
    'minimax/T2V-01': 'T2V-01',
    'minimax/T2V-01-Director': 'T2V-01-Director',
    'minimax/I2V-01': 'I2V-01',
    'minimax/I2V-01-live': 'I2V-01-live',
    'minimax/I2V-01-Director': 'I2V-01-Director',
    'minimax/S2V-01': 'S2V-01',
    'minimax/MiniMax-H3': 'MiniMax-H3',
    'minimax/MiniMax-H3-Max': 'MiniMax-H3-Max',
    'minimax/MiniMax-H3-Highspeed': 'MiniMax-H3-Highspeed',
    'minimax/MiniMax-H3-Lite': 'MiniMax-H3-Lite',
    'minimax/MiniMax-H3-Max-Turbo': 'MiniMax-H3-Max-Turbo',
    'minimax/MiniMax-H3-MG': 'MiniMax-H3-MG',
    'minimax/MiniMax-H3-NC': 'MiniMax-H3-NC',
  },
  sources: [
    page('text-to-image', 'image-generation-t2i', '/v1/image_generation'),
    page('image-to-image', 'image-generation-i2i', '/v1/image_generation'),
    page('h3-image-generations', 'image-generation-h3-generations', '/v1/images/generations'),
    page('h3-image-edits', 'image-generation-h3-edits', '/v1/images/edits'),
    page('text-to-video', 'video-generation-t2v', '/v1/video_generation'),
    page('image-to-video', 'video-generation-i2v', '/v1/video_generation'),
    page('first-last-frame', 'video-generation-fl2v', '/v1/video_generation'),
    page('subject-reference', 'video-generation-s2v', '/v1/video_generation'),
    page('video-v2', 'video-generation-v2-create', '/v2/video_generation'),
    {
      key: 'pricing',
      index: true,
      prices: true,
      url: 'https://platform.minimax.io/docs/pricing/overview.md',
      expect: 'text',
      extract: (md) => priceLines(md).filter((l) => l.startsWith('| ')).flatMap((l) => l.split(' | ')[0].match(/\b(?:MiniMax|[TIS]2V|image)-[\w.-]*\w/g) ?? []),
      snapshot: (md) => priceLines(md).join('\n') + '\n',
    },
    {
      key: 'pages',
      index: true,
      url: 'https://platform.minimax.io/docs/llms.txt',
      expect: 'text',
      extract: /\/docs\/api-reference\/(?:image|video)[\w-]*\.md/g,
    },
  ],
  acknowledged: [],
};
