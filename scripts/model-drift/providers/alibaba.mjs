// Alibaba Cloud Model Studio (DashScope, Bailian), direct: the international
// site's English docs, whose pages each have a `.md` twin (the HTML ones draw
// their text with a script).
//  - prices: the price page's Singapore tabs under "Image Generation" and "Video
//    Generation": the ids we compare, each with its prices. The rows charge
//    Singapore's.
//  - one source for each API page the adapters call: the ids its `model` field
//    names, and its request body's lines that give a field, a value or a limit
//    (a sentence with none of them churns, and is left out).
//  - retirements: index: the image and video models the offline plan names, by
//    date. A carried id that turns up there needs `retires_at`.
//  - guides: index: the docs index's API pages about images and video, so a new
//    model family shows up.
// The site meets a burst of requests with a CAPTCHA page (HTTP 200, HTML), which
// reads here as "HTML where text was expected": wait half an hour, then run again.
// Mapping mirrors `vendor_model` in litegen-core/src/providers/image/alibaba.rs
// and `vendor_models` in litegen-core/src/providers/video/alibaba.rs.

const DOCS = 'https://www.alibabacloud.com/help/en/model-studio';

const MODELS = {
  'alibaba/qwen-image-3.0-pro': 'qwen-image-3.0-pro',
  'alibaba/qwen-image-3.0': 'qwen-image-3.0',
  'alibaba/qwen-image-2.1-pro': 'qwen-image-2.1-pro',
  'alibaba/qwen-image-2.1-turbo': 'qwen-image-2.1-turbo',
  'alibaba/qwen-image-2.0-pro': 'qwen-image-2.0-pro',
  'alibaba/qwen-image-2.0': 'qwen-image-2.0',
  'alibaba/wan2.7-image-pro': 'wan2.7-image-pro',
  'alibaba/wan2.7-image': 'wan2.7-image',
  'alibaba/z-image-turbo': 'z-image-turbo',
  'alibaba/vidu-image': 'vidu/vidu-image_reference2image',
  'alibaba/happywan': 'happywan',
  'alibaba/happywan-prime': 'happywan-prime',
  // The same two models on a clip: `reference_task_type` says what for.
  'alibaba/happywan-edit-video': 'happywan',
  'alibaba/happywan-extend-video': 'happywan',
  'alibaba/happywan-prime-edit-video': 'happywan-prime',
  'alibaba/happywan-prime-extend-video': 'happywan-prime',
  'alibaba/wan3.0-video': 'wan3.0-video',
  'alibaba/wan3.0-video-prime': 'wan3.0-video-prime',
  'alibaba/happyhorse-1.1': ['happyhorse-1.1-t2v', 'happyhorse-1.1-i2v', 'happyhorse-1.1-r2v'],
  'alibaba/wan2.7-video': ['wan2.7-t2v-2026-06-12', 'wan2.7-i2v-2026-04-25', 'wan2.7-r2v-2026-06-12'],
  'alibaba/pixverse-v6': ['pixverse/pixverse-v6-t2v', 'pixverse/pixverse-v6-it2v', 'pixverse/pixverse-v6-kf2v', 'pixverse/pixverse-v6-r2v'],
  'alibaba/viduq3-mix': 'vidu/viduq3-mix_reference2video',
  'alibaba/viduq3-ad': 'vidu/viduq3-ad_reference2video',
  'alibaba/viduq2-pro-fast': 'vidu/viduq2-pro-fast_img2video',
};

/** The API pages, by the key of their snapshot. */
const PAGES = {
  'qwen-image': 'qwen-image-generation-and-editing-api-reference',
  'qwen-image-2': 'qwen-image-api',
  'qwen-image-2-edit': 'qwen-image-edit-api',
  'wan-image': 'wan-image-generation-and-editing-api-reference',
  'z-image': 'z-image-api-reference',
  'vidu-image': 'vidu-image-generation-api-reference',
  happywan: 'happywan-video-generation-api-reference',
  'wan3-video': 'wan3-video-generation-api-reference',
  'happyhorse-text': 'happyhorse-text-to-video-api-reference',
  'happyhorse-image': 'happyhorse-image-to-video-api-reference',
  'happyhorse-reference': 'happyhorse-reference-to-video-api-reference',
  'wan27-text': 'text-to-video-api-reference',
  'wan27-image': 'image-to-video-general-api-reference',
  'wan27-reference': 'wan-video-to-video-api-reference',
  'pixverse-text': 'pixverse-text-to-video-api-reference',
  'pixverse-image': 'pixverse-image-to-video-api-reference',
  'pixverse-frames': 'pixverse-keyframe-to-video-api-reference',
  'pixverse-reference': 'pixverse-reference-to-video-api-reference',
  'vidu-reference': 'vidu-reference-to-video-api-reference',
  'vidu-frame': 'vidu-image-to-video-api-reference',
};

/** An image or video model's id, wherever a page writes one. */
const ID = /(?<![\w/.-])(?:(?:vidu|pixverse|kling|minimax)\/[\w.-]*\w|(?:qwen-(?:mt-)?image|z-image|wan(?:x)?\d|happyhorse|happywan)[\w.-]*\w|happywan)(?![\w-])/gi;

/** Markdown (and the tags its tables are written in) as plain text. */
const plain = (s) =>
  s
    .replace(/<\/p>|<br\s*\/?>/g, ' ')
    .replace(/<[^>]+>/g, '')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/\\([\\`*_{}[\]()#+\-.!|~<>$])/g, '$1')
    .replace(/\s+/g, ' ')
    .trim();

/** A table's rows, each a list of its cells; a cell that spans rows is on each. */
function tableRows(html) {
  const spans = [];
  return [...html.matchAll(/<tr>([\s\S]*?)<\/tr>/g)].map(([, tr]) => {
    const cells = [...tr.matchAll(/<t[dh]([^>]*)>([\s\S]*?)<\/t[dh]>/g)].map(([, attributes, body]) => ({
      rows: Number(attributes.match(/rowSpan=\{(\d+)\}/)?.[1] ?? 1),
      text: plain(body),
    }));
    const row = [];
    for (let c = 0; cells.length || spans[c]?.rows; c++) {
      if (!spans[c]?.rows) spans[c] = cells.shift();
      spans[c].rows--;
      row.push(spans[c].text);
    }
    return row;
  });
}

/** Singapore's price tables: { family, rows }, the free quota's column left out. */
function singaporePrices(md) {
  const found = md.split(/^(?=## )/m).flatMap((section) => {
    const [, kind] = section.match(/^## ((?:Image|Video) Generation)\b/) ?? [];
    if (!kind) return [];
    return section.split(/^(?=#{3,4} )/m).flatMap((part) => {
      const family = plain(part.match(/^#{3,4} (.+)$/m)?.[1] ?? '');
      const [, tab] = part.match(/<Tab title="Singapore"[^>]*>([\s\S]*?)<\/Tab>/) ?? [];
      const [header, ...rest] = tab ? tableRows(tab) : [];
      // A second table of the tab repeats the header.
      const rows = rest.filter(([model]) => model !== header[0]);
      if (!rows.length) return [];
      const kept = header.flatMap((title, c) => (/free quota/i.test(title) ? [] : [c]));
      return [{ family: `${kind}: ${family}`, rows: rows.map((row) => kept.map((c) => row[c])) }];
    });
  });
  if (!found.length) throw new Error('no Singapore price table under "Image Generation" or "Video Generation" — the price page was restructured');
  return found;
}

/** The body of the call the adapters make: the page's last one (the ones before are the OpenAI-compatible and the synchronous call). */
function requestBody(md) {
  const start = [...md.matchAll(/^ *#{4,6} Request body\b.*$/gim)].at(-1);
  const body = start && md.slice(start.index + start[0].length);
  const end = body ? body.search(/^ *#{4,6} Response parameters\b/im) : -1;
  if (end < 0) throw new Error('no "Request body" before "Response parameters" — the page was restructured');
  return body.slice(0, end).replace(/^ *```[\s\S]*?^ *```[ \t]*$/gm, '');
}

/** The ids a page's `model` field names. */
function modelField(md) {
  const field = requestBody(md).match(/<strong>model<\/strong>.*\n([\s\S]*?)(?=<strong>|<\/td>)/)?.[1] ?? '';
  return [...new Set(plain(field).match(ID) ?? [])];
}

/** The lines that give a field, a value or a limit; a table's row is one line, unless the page lays its fields out in rows. */
const facts = (text) =>
  text
    .replace(/<tr>[\s\S]*?<\/tr>/g, (tr) => (/<strong>[\w.-]+<\/strong> *`/.test(tr) ? tr : `\n${tableRows(tr)[0].join(' | ')}\n`))
    .split('\n')
    .map(plain)
    .filter((line) => /[`\d]/.test(line) && !/^(- )?(for )?examples?\b/i.test(line));

function request(md) {
  const [, sizes = ''] = md.split(/^## Supported Image Sizes.*$/m);
  return [`models: ${modelField(md).sort().join(', ')}`, ...facts(requestBody(md)), ...facts(sizes)].join('\n') + '\n';
}

/** The offline plan: [date, the image and video models it names]. */
function retirements(md) {
  const plans = md
    .split('\n')
    .filter((line) => /^\|.*\b20\d\d\b/.test(line))
    .map((line) => {
      const [date, models = ''] = plain(line).split('|').filter((cell) => cell.trim());
      return [date.trim(), [...new Set(models.match(ID) ?? [])].sort()];
    })
    .filter(([, models]) => models.length);
  if (!plans.length) throw new Error('the offline plan names no image or video model — the page was restructured');
  return plans;
}

/** The docs index's API pages about images and video, as "title: page". */
const mediaApis = (index) =>
  [...index.matchAll(/^- \[([^\]]+)\]\(https:\/\/[^)]*\/model-studio\/([^)]+)\.md\)/gm)]
    .filter(([, title, page]) => /-api(-reference)?$/.test(page) && /image|video|\bwanx?\b|qwen-image|happy(horse|wan)|vidu|pixverse|kling/i.test(`${title} ${page}`))
    .map(([, title, page]) => `${title}: ${page}`)
    .sort();

const OFFLINE = 'goes offline on March 1, 2027 (model-depreciation, 2026-12-23)';

export default {
  provider: 'alibaba',
  models: MODELS,
  acknowledged: [
    { pattern: /^(happyhorse-1\.0|wan2\.[1256]|wanx2\.[01])-/, reason: `Wan 2.1 to 2.6 and HappyHorse 1.0: ${OFFLINE}, but for the two below` },
    { pattern: /^wan2\.7-(t2v|r2v|videoedit)$/, reason: `${OFFLINE}; the rows send the dated ids, which don't` },
    { pattern: /^wan2\.2-t2i-flash$/, reason: 'not on the offline list, but two generations old on an API of its own (text2image/image-synthesis): left for the user to decide (2026-12-23)' },
    { pattern: /^wan2\.6-i2v$/, reason: 'only its US mode is on the offline list, but Wan 2.7 costs the same and does more: left for the user to decide (2026-12-23)' },
    { pattern: /^wan2\.7-(i2v|t2v-2026-04-25)$/, reason: 'other ids of Wan 2.7: the row sends wan2.7-i2v-2026-04-25 and the newer wan2.7-t2v-2026-06-12' },
    { pattern: /^qwen-image-2\.0(-pro)?-\d{4}-\d{2}-\d{2}$/, reason: 'dated snapshot of a model carried by its alias' },
    { pattern: /^qwen-mt-image-2\.0$/, reason: 'translates the text in a picture: no litegen operation does (2026-12-23)' },
    { pattern: /^happywan-prime-us$/, reason: "HappyWan Prime's United States-only id, for Virginia: a model_mapping away" },
    { pattern: /^vidu\/viduq3-drama_reference2video$/, reason: 'bills the length it chooses, which can pass the one asked for: left for the user to decide (2026-12-23)' },
  ],
  sources: [
    {
      key: 'prices',
      typings: false,
      url: `${DOCS}/model-pricing.md`,
      expect: 'text',
      extract: (md) => singaporePrices(md).flatMap(({ rows }) => rows.flatMap(([model]) => model.match(ID)?.slice(0, 1) ?? [])),
      snapshot: (md) =>
        singaporePrices(md)
          .map(({ family, rows }) => [family, ...rows.map((row) => `  ${row.join(' | ')}`)].join('\n'))
          .join('\n\n') + '\n',
    },
    ...Object.entries(PAGES).map(([key, page]) => ({ key, url: `${DOCS}/${page}.md`, expect: 'text', extract: modelField, snapshot: request })),
    {
      key: 'retirements',
      index: true,
      url: `${DOCS}/model-depreciation.md`,
      expect: 'text',
      extract: (md) => retirements(md).map(([date]) => date),
      snapshot: (md) => retirements(md).map(([date, models]) => `${date}\n${models.map((m) => `  ${m}`).join('\n')}`).join('\n\n') + '\n',
    },
    {
      key: 'guides',
      index: true,
      url: 'https://www.alibabacloud.com/help/en/model-studio/llms.txt',
      expect: 'text',
      extract: mediaApis,
      snapshot: (index) => mediaApis(index).join('\n') + '\n',
    },
  ],
};
