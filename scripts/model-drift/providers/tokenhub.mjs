// Tencent TokenHub (大模型服务平台 TokenHub, docs product 1823): Tencent's model
// hub and Hunyuan's new home ("腾讯混元大模型相关功能将逐步迁移至 TokenHub。迁移后，原平台
// 将不再新增模型能力，并停止支持新购模型服务。" — the hunyuan / vclm / aiart billing
// pages). One Bearer API key, host https://tokenhub.tencentmaas.com. The old
// Tencent Cloud API stays as `hunyuan` (providers/hunyuan.mjs) for the buyers
// who still use it.
//
// Tencent's docs center server-renders these pages (Slate HTML). Sources:
//   models      模型列表: the image, video and 3D generation tables — every
//               `model（调用参数）` id TokenHub serves. A new id shows up here
//               first; a retirement shows as a changed snapshot (the name
//               gains "（YYYY-MM-DD 下线）").
//   hy-image    Hy 生图调用指南: hy-image-v3.5's and its preview's endpoint and
//               parameter tables (the adapter's contract) and the reference limits.
//   hy-video    Hy 生视频调用指南: hy-video-v1.5's submit and query tables.
//   wand-video  WAND 生视频调用指南: wand-vega-video-1.0-lite's submit (content
//               parts and roles) and query tables.
//   prices      模型价格: every image, video and 3D price row, so a price change
//               shows as `changed`.
//
//   kling-video Kling 生视频调用指南: the resold Kling models' text-to-video,
//               image-to-video and task-query tables.
//   seedream-image  Seedream 生图调用指南: the resold Seedream models' table.
//   minimax-video   MiniMax 生视频调用指南: v2.3's flat and H3's content shapes.
//   pixverse-video  PixVerse 生视频调用指南: its four endpoints and the task query.
//   kling-image     Kling 生图调用指南: v3's, the omni models' and 4.0's fields, its
//                   long images', the task query.
//   vidu-image      Vidu 生图调用指南: vidu-image-q2's fields and the task query.
//   vidu-video      Vidu 生视频调用指南: the four endpoints, the task query and the
//                   duration table (各接口时长取值速查).
//   minimax-image   MiniMax 生图调用指南: text-to-image's and the edits' fields.
//   hidream-image   HiDream 生图调用指南: both models' fields, the sizes and the
//                   reference limits.
//   magi-video      MAGI 生视频调用指南: the submit and query tables, the media limits.
//   hy-3d, hy-3d-flash, hy-3d-polygen, hy-3d-polygen-flash  The Hy3D 3.6 and
//                   PolyGen Image 3.0 guides: each submit's and query's fields.
//   notices         产品公告: the titles of TokenHub's own notices that touch image,
//                   video or 3D models. A shutdown is announced here, and the other
//                   pages can keep listing the model after it (YT-Video-2.0, ended
//                   2026-09-30, was still on the model list and the price page on
//                   2026-12-23).
//
// TokenHub's resold models are carried as TokenHub routes even where litegen
// also calls the vendor direct (the user, 2026-11-04: "like how litellm can
// still use openrouter"); skips name a real reason (a shutdown, no price, a
// feature litegen has no shape for).
//
// Mapping mirrors litegen-core/src/providers/image/tokenhub.rs,
// video/tokenhub.rs (`route`) and model3d/tokenhub.rs (`MODELS`): the endpoint
// and the `model` value sent.

const DOCS = 'https://cloud.tencent.com/document/product/1823';

/** Acknowledge a list of upstream ids with one reason, as decided on a day. */
const skip = (reason, ids, on = '2026-11-04') => ids.map((id) => ({ id, reason: `skipped ${on}: ${reason}` }));

const ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ' };

/** Visible text of an HTML fragment, whitespace collapsed (zero-width and BOM characters dropped). */
const htmlText = (s) =>
  s
    .replace(/<br\s*\/?>|<\/(?:div|p|li)>/gi, ' ')
    .replace(/<[^>]+>/g, '')
    .replace(/&(?:#(\d+)|#x([0-9a-f]+)|(\w+));/gi, (m, dec, hex, name) =>
      dec ? String.fromCodePoint(+dec) : hex ? String.fromCodePoint(parseInt(hex, 16)) : (ENTITIES[name.toLowerCase()] ?? m),
    )
    .replace(/[​‌‍﻿]/g, '')
    .replace(/\s+/g, ' ')
    .trim();

/**
 * A docs page as its structural blocks, in document order: headings (h2-h4),
 * tables (rows of cell text) and endpoint lines (a `<code>` that is exactly
 * "GET|POST https://…"). Prose paragraphs are left out: they churn, and the
 * contract is in the tables.
 */
function docBlocks(html) {
  const body = html.replace(/<script\b[\s\S]*?<\/script>/gi, '');
  const blocks = [];
  for (const m of body.matchAll(/<h([2-4])\b[^>]*>([\s\S]*?)<\/h\1>|<table\b[\s\S]*?<\/table>|<code>([\s\S]*?)<\/code>/gi)) {
    if (m[1]) {
      blocks.push({ kind: 'heading', level: Number(m[1]), text: htmlText(m[2]) });
    } else if (m[3] === undefined) {
      const rows = [...m[0].matchAll(/<tr\b[\s\S]*?<\/tr>/gi)].map((r) =>
        [...r[0].matchAll(/<t[hd]\b[^>]*>([\s\S]*?)<\/t[hd]>/gi)].map((c) => htmlText(c[1]).replace(/\|/g, '\\|')),
      );
      blocks.push({ kind: 'table', rows });
    } else if (/^(?:GET|POST) https:\/\/\S+$/.test(htmlText(m[3]))) {
      blocks.push({ kind: 'endpoint', text: htmlText(m[3]) });
    }
  }
  if (!blocks.some((b) => b.kind === 'table')) throw new Error('no tables on the page — the docs center stopped server-rendering it, or it moved');
  return blocks;
}

/** The `model` column of the page's model-list table ("model 参数值" / "model 参数值（模型 ID）"). */
function tokenhubModelIds(html) {
  const table = docBlocks(html).find((b) => b.kind === 'table' && b.rows[0]?.some((c) => /^model 参数值/.test(c)));
  if (!table) throw new Error('no model list table (a "model 参数值" column) — the page was restructured');
  const col = table.rows[0].findIndex((c) => /^model 参数值/.test(c));
  const ids = table.rows.slice(1).map((r) => r[col] ?? '');
  const bad = ids.filter((id) => !/^[a-z][\w.-]*$/i.test(id));
  if (bad.length) throw new Error(`model list cells that are not ids: ${bad.join(', ')} — the table layout changed`);
  return ids;
}

/**
 * The page's endpoints and tables under the h2 sections `keep` matches, each
 * headed by its "h2 › h3 › h4" path, skipping h3 subsections `drop` matches
 * (error codes, request/response examples). Throws when a kept section is gone.
 */
function tokenhubExcerpt(html, { keep, drop }) {
  const out = [];
  const path = [];
  const seen = new Set();
  let printed = '';
  for (const b of docBlocks(html)) {
    if (b.kind === 'heading') {
      path.length = b.level - 2;
      path[b.level - 2] = b.text;
      continue;
    }
    const h2 = path[0] ?? '';
    const pattern = keep.find((k) => k.test(h2));
    if (!pattern || (path[1] && drop.test(path[1]))) continue;
    seen.add(pattern);
    const at = path.filter(Boolean).join(' › ');
    if (at !== printed) out.push(`\n## ${at}`);
    printed = at;
    out.push(b.kind === 'endpoint' ? b.text : b.rows.map((r) => `| ${r.join(' | ')} |`).join('\n'));
  }
  const gone = keep.filter((k) => !seen.has(k));
  if (gone.length) throw new Error(`no endpoint or table under a section matching ${gone.join(', ')} — the page was restructured`);
  return out.join('\n').trim() + '\n';
}

/** The model a one-model guide calls: its `model` row's "默认为 hy-3d-3.6". */
function defaultModelId(html) {
  const row = docBlocks(html).flatMap((b) => (b.kind === 'table' ? b.rows : [])).find((r) => r[0] === 'model');
  const id = row?.join(' ').match(/默认为 ([a-z][\w.-]*[a-z0-9])/i)?.[1];
  if (!id) throw new Error('no `model` row with its default id ("默认为 …") — the page was restructured');
  return id;
}

/** The notices (title | date) whose title names an image, video or 3D model line, or a platform's end. */
function mediaNotices(html) {
  const table = docBlocks(html).find((b) => b.kind === 'table' && b.rows[0]?.[0] === '公告标题');
  if (!table) throw new Error('no notice table (a "公告标题" column) — the page was restructured');
  const media = /视频|视觉|生图|图像|3D|Image|Video|Kling|Vidu|Seedream|PixVerse|HiDream|MAGI|WAND|平台下线|混元.*下线/i;
  const rows = table.rows.slice(1).filter((r) => media.test(r[0] ?? ''));
  if (!rows.length) throw new Error('no notice names an image, video or 3D model — the titles were reworded');
  return rows;
}

const NOT_CONTRACT = /错误码|示例/; // error-code and example subsections
/** Cells of a table row with its rowspan continuations' empty first cell kept empty. */
const firstCell = (row) => (row[0] ?? '').replace(/[​-‍﻿]/g, '').trim();

/**
 * The generation tables of the model list (h3 图像生成 / 视频生成 / 3D 生成 under
 * h2 视觉模型), as rows of [section, name, id, task types]. Throws when a
 * section or its `model（调用参数）` column is gone.
 */
function generationRows(html) {
  const rows = [];
  const seen = new Set();
  let h2 = '';
  let h3 = '';
  for (const b of docBlocks(html)) {
    if (b.kind === 'heading') {
      if (b.level === 2) [h2, h3] = [b.text, ''];
      if (b.level === 3) h3 = b.text;
      continue;
    }
    if (b.kind !== 'table' || h2 !== '视觉模型' || !/^(图像生成|视频生成|3D 生成)$/.test(h3)) continue;
    const head = b.rows[0];
    const col = head.findIndex((c) => /^model（调用参数）/.test(c));
    const task = head.findIndex((c) => c === '任务类型');
    if (col < 0) throw new Error(`the ${h3} table has no "model（调用参数）" column — the page was restructured`);
    seen.add(h3);
    for (const r of b.rows.slice(1)) rows.push([h3, r[0] ?? '', r[col] ?? '', task < 0 ? '' : (r[task] ?? '')]);
  }
  const gone = ['图像生成', '视频生成', '3D 生成'].filter((s) => !seen.has(s));
  if (gone.length) throw new Error(`no model table under 视觉模型 › ${gone.join(', ')} — the page was restructured`);
  const bad = rows.filter((r) => !/^[a-z][\w.-]*$/i.test(r[2]));
  if (bad.length) throw new Error(`model cells that are not ids: ${bad.map((r) => r[2]).join(', ')} — the table layout changed`);
  return rows;
}

/**
 * The 视觉模型 price tables' rows (rowspan continuations included), each
 * table headed by its section. Throws when none is found.
 */
function tencentPriceRows(html) {
  const out = [];
  let h3 = '';
  let h4 = '';
  for (const b of docBlocks(html)) {
    if (b.kind === 'heading') {
      if (b.level === 3) [h3, h4] = [b.text, ''];
      if (b.level === 4) h4 = b.text;
      continue;
    }
    if (b.kind !== 'table' || h3 !== '视觉模型' || !/^(图片生成|视频生成|3D 生成)$/.test(h4)) continue;
    let current = '';
    let printed = false;
    for (const r of b.rows.slice(1)) {
      const name = firstCell(r);
      if (name) current = name;
      if (!current) continue;
      if (!printed) out.push(`\n## ${h4} › ${b.rows[0].join(' | ')}`);
      printed = true;
      out.push(`| ${r.join(' | ')} |`);
    }
  }
  if (!out.length) throw new Error('no price rows under 视觉模型 — the price page was restructured');
  return out.join('\n').trim() + '\n';
}

export default {
  provider: 'tokenhub',
  models: {
    'tokenhub/hy-image-v3.5': 'hy-image-v3.5',
    'tokenhub/hy-image-v3.5-preview': 'hy-image-v3.5-preview',
    'tokenhub/hy-video-v1.5': 'hy-video-v1.5',
    'tokenhub/wand-vega-video-1.0-lite': 'wand-vega-video-1.0-lite',
    'tokenhub/kling-video-v2.5-turbo': 'kling-video-v2.5-turbo',
    'tokenhub/kling-video-v2.6': 'kling-video-v2.6',
    'tokenhub/kling-video-v3': 'kling-video-v3',
    'tokenhub/kling-video-v3-turbo': 'kling-video-v3-turbo',
    'tokenhub/kling-video-v4': 'kling-video-v4',
    'tokenhub/kling-video-v4-flash': 'kling-video-v4-flash',
    'tokenhub/seedream-image-v5.5': 'seedream-image-v5.5',
    'tokenhub/seedream-image-v5.0-pro': 'seedream-image-v5.0-pro',
    'tokenhub/seedream-image-v5.0-flash': 'seedream-image-v5.0-flash',
    'tokenhub/minimax-video-v2.3': 'minimax-video-v2.3',
    'tokenhub/minimax-video-v2.3-fast': 'minimax-video-v2.3-fast',
    'tokenhub/minimax-video-h3': 'minimax-video-h3',
    'tokenhub/minimax-video-h3-max': 'minimax-video-h3-max',
    'tokenhub/minimax-video-h3-highspeed': 'minimax-video-h3-highspeed',
    'tokenhub/minimax-video-h3-lite': 'minimax-video-h3-lite',
    'tokenhub/minimax-image-h3': 'minimax-image-h3',
    'tokenhub/minimax-image-h3-highspeed': 'minimax-image-h3-highspeed',
    'tokenhub/hidream-image-o1-1.5': 'hidream-image-o1-1.5',
    'tokenhub/hidream-image-o1-1.5-edit': 'hidream-image-o1-1.5-edit',
    'tokenhub/magi-video-v2': 'magi-video-v2',
    'tokenhub/pixverse-video-v6.0': 'pixverse-video-v6.0',
    'tokenhub/pixverse-video-v6.0-max': 'pixverse-video-v6.0-max',
    'tokenhub/pixverse-video-c1': 'pixverse-video-c1',
    'tokenhub/pixverse-video-v5.6': 'pixverse-video-v5.6',
    'tokenhub/kling-image-v3': 'kling-image-v3',
    'tokenhub/kling-image-o1': 'kling-image-o1',
    'tokenhub/kling-image-v3-omni': 'kling-image-v3-omni',
    'tokenhub/kling-image-v4': 'kling-image-v4',
    'tokenhub/kling-image-v4-long': 'kling-image-v4-long',
    'tokenhub/vidu-image-q2': 'vidu-image-q2',
    'tokenhub/vidu-video-q4-preview': 'vidu-video-q4-preview',
    'tokenhub/vidu-video-q3-pro': 'vidu-video-q3-pro',
    'tokenhub/vidu-video-q3-turbo': 'vidu-video-q3-turbo',
    'tokenhub/vidu-video-q3': 'vidu-video-q3',
    'tokenhub/vidu-video-q2': 'vidu-video-q2',
    'tokenhub/vidu-video-q2-pro': 'vidu-video-q2-pro',
    'tokenhub/vidu-video-q2-turbo': 'vidu-video-q2-turbo',
    'tokenhub/kling-video-v3-omni': 'kling-video-v3-omni',
    'tokenhub/kling-video-o1': 'kling-video-o1',
    'tokenhub/hy-3d-3.6': 'hy-3d-3.6',
    'tokenhub/hy-3d-3.6-flash': 'hy-3d-3.6-flash',
    'tokenhub/hy-3d-polygen-image-3.0': 'hy-3d-polygen-image-3.0',
    'tokenhub/hy-3d-polygen-flash-image-3.0': 'hy-3d-polygen-flash-image-3.0',
  },
  sources: [
    {
      key: 'models',
      url: `${DOCS}/130051`,
      expect: 'html',
      extract: (html) => generationRows(html).map((r) => r[2]),
      snapshot: (html) =>
        generationRows(html)
          .map(([section, name, id, task]) => `${section} | ${name} | ${id} | ${task}`)
          .join('\n') + '\n',
    },
    {
      key: 'hy-image',
      url: `${DOCS}/135745`,
      expect: 'html',
      extract: (html) => tokenhubModelIds(html),
      snapshot: (html) => tokenhubExcerpt(html, { keep: [/^概述$/, /^Hy-Image-3\.5 图片生成/, /^Hy-Image-3\.5-preview /, /^附录$/], drop: NOT_CONTRACT }),
    },
    {
      key: 'hy-video',
      url: `${DOCS}/137202`,
      expect: 'html',
      extract: (html) => tokenhubModelIds(html),
      snapshot: (html) => tokenhubExcerpt(html, { keep: [/^概述$/, /^视频生成$/, /^查询任务结果$/], drop: NOT_CONTRACT }),
    },
    {
      key: 'wand-video',
      url: `${DOCS}/138195`,
      expect: 'html',
      extract: (html) => tokenhubModelIds(html),
      snapshot: (html) => tokenhubExcerpt(html, { keep: [/^概述$/, /^视频生成$/, /^查询任务结果$/], drop: NOT_CONTRACT }),
    },
    {
      key: 'kling-video',
      url: `${DOCS}/135742`,
      expect: 'html',
      extract: (html) => tokenhubModelIds(html),
      snapshot: (html) => tokenhubExcerpt(html, { keep: [/^概述$/, /^文生视频$/, /^图生视频$/, /^全能视频生成/, /^查询任务结果$/], drop: NOT_CONTRACT }),
    },
    {
      key: 'seedream-image',
      url: `${DOCS}/136609`,
      expect: 'html',
      extract: (html) => tokenhubModelIds(html),
      snapshot: (html) => tokenhubExcerpt(html, { keep: [/^概述$/, /^图片生成$/], drop: NOT_CONTRACT }),
    },
    {
      key: 'minimax-video',
      url: `${DOCS}/135737`,
      expect: 'html',
      extract: (html) => tokenhubModelIds(html),
      snapshot: (html) => tokenhubExcerpt(html, { keep: [/^概述$/, /^文生视频$/, /^图生视频/, /^多模态参考生视频/, /^查询任务结果$/], drop: NOT_CONTRACT }),
    },
    {
      key: 'pixverse-video',
      url: `${DOCS}/135325`,
      expect: 'html',
      extract: (html) => tokenhubModelIds(html),
      snapshot: (html) => tokenhubExcerpt(html, { keep: [/^概述$/, /^文生视频$/, /^图生视频$/, /^首尾帧生视频$/, /^参考生视频$/, /^查询任务结果$/], drop: NOT_CONTRACT }),
    },
    {
      key: 'kling-image',
      url: `${DOCS}/138803`,
      expect: 'html',
      extract: (html) => tokenhubModelIds(html),
      snapshot: (html) => tokenhubExcerpt(html, { keep: [/^概述$/, /^图片生成（Kling-Image-v3）/, /^Omni 图片生成/, /^图片生成（Kling-Image-v4）/, /^长图生成/, /^查询任务$/], drop: NOT_CONTRACT }),
    },
    {
      key: 'vidu-image',
      url: `${DOCS}/135746`,
      expect: 'html',
      extract: (html) => tokenhubModelIds(html),
      snapshot: (html) => tokenhubExcerpt(html, { keep: [/^概述$/, /^图片生成$/, /^查询任务结果$/], drop: NOT_CONTRACT }),
    },
    {
      key: 'vidu-video',
      url: `${DOCS}/135756`,
      expect: 'html',
      extract: (html) => tokenhubModelIds(html),
      snapshot: (html) => tokenhubExcerpt(html, { keep: [/^概述$/, /^文生视频$/, /^图生视频$/, /^多图参考生视频$/, /^首尾帧生视频$/, /^查询任务结果$/, /^附录$/], drop: NOT_CONTRACT }),
    },
    {
      key: 'minimax-image',
      url: `${DOCS}/140911`,
      expect: 'html',
      extract: (html) => tokenhubModelIds(html),
      snapshot: (html) => tokenhubExcerpt(html, { keep: [/^概述$/, /^文生图$/, /^图片编辑$/, /^输出参数$/], drop: NOT_CONTRACT }),
    },
    {
      key: 'hidream-image',
      url: `${DOCS}/140689`,
      expect: 'html',
      extract: (html) => tokenhubModelIds(html),
      snapshot: (html) => tokenhubExcerpt(html, { keep: [/^概述$/, /^HiDream-O1-Image-1\.5 /, /^HiDream-O1-Image-Edit-1\.5 /, /^附录$/], drop: NOT_CONTRACT }),
    },
    {
      key: 'magi-video',
      url: `${DOCS}/142075`,
      expect: 'html',
      extract: (html) => tokenhubModelIds(html),
      snapshot: (html) => tokenhubExcerpt(html, { keep: [/^概述$/, /^创建生成任务$/, /^查询任务结果$/, /^附录$/], drop: NOT_CONTRACT }),
    },
    // One guide a model: no model list, so the id is the `model` row's default.
    ...[
      ['hy-3d', 141364, [/^接口文档$/, /^数据结构$/]],
      ['hy-3d-flash', 142355, [/^接口文档$/, /^数据结构$/]],
      ['hy-3d-polygen', 141535, [/^接口文档$/]],
      ['hy-3d-polygen-flash', 141651, [/^接口文档$/]],
    ].map(([key, page, keep]) => ({
      key,
      url: `${DOCS}/${page}`,
      expect: 'html',
      extract: (html) => [defaultModelId(html)],
      snapshot: (html) => tokenhubExcerpt(html, { keep, drop: NOT_CONTRACT }),
    })),
    {
      key: 'notices',
      index: true,
      url: `${DOCS}/130758`,
      expect: 'html',
      extract: (html) => mediaNotices(html).map((r) => r[0]),
      snapshot: (html) => mediaNotices(html).map((r) => r.join(' | ')).join('\n') + '\n',
    },
    {
      key: 'prices',
      prices: true,
      index: true,
      url: `${DOCS}/130055`,
      expect: 'html',
      extract: (html) => [...new Set([...tencentPriceRows(html).matchAll(/^\| ([A-Za-z][^|]*?) \|/gm)].map((m) => m[1]))],
      snapshot: (html) => tencentPriceRows(html),
    },
  ],
  acknowledged: [
    { pattern: /^(kl|vd)-video-/, reason: 'TokenHub took this old version offline on 2026-09-15 ("（2026-09-15下线）"); its token-billed successor is listed beside it' },
    ...skip('TokenHub retires it on 2026-11-24 ("Seedream-Image-v5.0-lite （2026-11-24 下线）")', ['seedream-image-v5.0-lite']),
    ...skip(
      'TokenHub stopped taking its jobs on 2026-09-30 ("HY、YT系列视频生成旧版本模型将于 北京时间 2026 年 9 月 30 日 00:00 起 正式下线，停止发起任务调用", https://cloud.tencent.com/announce/detail/2442); the model list and the price page still show it',
      ['yt-video-2.0'],
      '2026-12-23',
    ),
    {
      pattern: /^(tripo-3d|hi3d|rodin-gen-3d)-/,
      reason:
        "skipped 2026-12-23: resold 3D, each vendor's own body on the 3D API the Hy3D models use (model3d/tokenhub.rs) — add them once a live run with a TokenHub key has shown a Hy3D job delivered",
    },
    ...skip('TokenHub retires it on 2026-11-12 ("Hy-Image-3.0 （2026-11-12 下线）"); its successor hy-image-v3.5-preview is carried', ['hy-image-v3']),
    ...skip('an old per-image version TokenHub took offline on 2026-09-15 ("（2026-09-15下线）")', ['hy-image-v3.0', 'hy-image-lite']),
    ...skip(
      'the model list\'s spelling of HY-Video-1.5; the API guide gives "model … 取值：hy-video-v1.5", which tokenhub/hy-video-v1.5 sends (an operator can swap it with model_mapping)',
      ['hy-video-1.5'],
    ),
    ...skip(
      'WAND-Vega image (lite, flash and pro have a price now, 1.5-pro none): its `size` still lists no accepted values ("1K / 2K / 4K" tiers and eight ratios, 1024x1024 in the examples), and the prompt limit is 32000 in the guide and 2000 in the overview — a live run would settle both',
      ['wand-vega-image-lite', 'wand-vega-image-flash', 'wand-vega-image-pro'],
      '2026-12-23',
    ),
    ...skip(
      'documented in full (3–60 s, up to 2K, 30 reference images) but absent from the price table — carry it the day a price is published',
      ['pixverse-video-v7'],
      '2026-12-23',
    ),
    ...skip('effect templates billed by the tokens a job happens to use ("按实际产生的tokens * 单价计费"), so no quote, and no guide documents it', ['kling-video-effects'], '2026-12-23'),
    ...skip(
      'a 3D previsualisation agent, not a clip: language-model tokens in and out plus cloud rendering by the minute, answering with Blender scenes',
      ['wand-vega-previs-1.0-pro', 'wand-vega-previs-1.0-lite', 'wand-vega-previs-1.0-flash'],
      '2026-12-23',
    ),
    ...skip('template/app action (portrait driving, effect templates), not a general generation model', ['yt-video-humanactor', 'yt-video-fx']),
    ...skip('world model: a 360° panorama or a walkable 3DGS/mesh scene, not built yet', ['hy-world2-panorama', 'hy-world2-scene']),
    ...skip('a live world streamed over a WebSocket and billed by the second it runs: litegen has no streaming job', ['hy-nomas-v1.0'], '2026-12-23'),
    ...skip(
      'motion transfer (a character image plus a motion reference video by URL, "动作控制"): litegen carries no motion-control operation on any route yet',
      ['kling-video-motion-control-v3.0', 'kling-video-motion-control-v2.6'],
    ),
    ...skip('TokenHub retires it on 2027-01-04 ("北京时间 2027 年 1 月 4 日 00:00", https://cloud.tencent.com/announce/detail/2617); hy-3d-3.6 is carried', ['hy-3d-3.0', 'hy-3d-3.1'], '2026-12-23'),
    ...skip('superseded by hy-3d-3.6-flash, which is carried (15 to 25 credits a job against 10 to 30)', ['hy-3d-express'], '2026-12-23'),
    ...skip('a 3D tool on an existing mesh or rig (components, format, motion, retopology, rigging, texture, UV, low-poly), not built yet', [
      'hy-3d-component',
      'hy-3d-format',
      'hy-3d-motion',
      'hy-3d-retopology',
      'hy-3d-rigging',
      'hy-3d-texture',
      'hy-3d-uv',
      'hy-3d-polygen-mesh',
      'hy-3d-polygen-image',
    ]),
    ...skip(
      'a 3D tool on an existing mesh by its public URL (texture, UV, low-poly), not built yet: litegen has texture and remesh tasks, but publishes only images for a vendor to fetch, and has no UV task',
      ['hy-3d-texture-3.6', 'hy-3d-texture-3.6-flash', 'hy-3d-uv-3.0', 'hy-3d-uv-4.0', 'hy-3d-polygen-mesh-3.0', 'hy-3d-polygen-flash-mesh-3.0'],
      '2026-12-23',
    ),
  ],
};
