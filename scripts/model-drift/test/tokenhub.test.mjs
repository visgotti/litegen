// TokenHub's definition reads Tencent's server-rendered docs pages: the
// model list's generation tables and the price page's Tencent rows.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import def from '../providers/tokenhub.mjs';

const source = (key) => def.sources.find((s) => s.key === key);
const table = (head, rows) =>
  `<table><tr>${head.map((h) => `<th>${h}</th>`).join('')}</tr>${rows.map((r) => `<tr>${r.map((c) => `<td>${c}</td>`).join('')}</tr>`).join('')}</table>`;

const MODEL_LIST = `<h2>语言模型</h2>${table(['模型名称', 'model（调用参数）', '能力支持'], [['Hy-T1', 'hunyuan-t1', '深度思考']])}
<h2>视觉模型</h2><h3>图像生成</h3>${table(['模型名称', 'model（调用参数）', '模型介绍', '任务类型', '默认并发数'], [
  ['Hy-Image-3.5-preview', 'hy-image-v3.5-preview', '…', '文生图 图生图', '5'],
  ['Hy-Image-3.0 （2026-11-12 下线）', 'hy-image-v3', '…', '文生图', '5'],
])}<h3>视频生成</h3>${table(['模型名称', 'model（调用参数）', '模型介绍', '任务类型', '默认并发数'], [['Kling-Video-V3', 'kling-video-v3', '…', '文生视频', '5']])}
<h3>3D 生成</h3>${table(['模型名称', 'model（调用参数）', '模型介绍', '任务类型', '默认并发数'], [['HY-3D-3.1', 'hy-3d-3.1', '…', '文生3D', '3']])}`;

test('the model list yields every generation id, and only those', () => {
  assert.deepEqual(source('models').extract(MODEL_LIST), ['hy-image-v3.5-preview', 'hy-image-v3', 'kling-video-v3', 'hy-3d-3.1']);
  assert.match(source('models').snapshot(MODEL_LIST), /图像生成 \| Hy-Image-3\.0 （2026-11-12 下线） \| hy-image-v3 \| 文生图/, 'a retirement date shows as a change');
});

test('a model list that lost a generation section is a broken source', () => {
  assert.throws(() => source('models').extract(MODEL_LIST.replace(/<h3>3D 生成<\/h3>[\s\S]*$/, '')), /3D 生成/);
});

test('the price snapshot keeps every row, with its rowspan continuations', () => {
  const html = `<h3>视觉模型</h3><h4>图片生成</h4>${table(['模型名称', '功能', '分辨率', 'Token 单价', 'Token 用量', '折合参考费用'], [
    ['Hy-Image-3.5-preview', '文生图', '1K', '10 元/百万 tokens', '15,000 tokens/张', '0.15 元/张'],
    ['﻿', '﻿', '4K', '﻿', '20,000 tokens/张', '0.2 元/张'],
    ['Kling-Image-v3', '文生图', '1K / 2K', '10 元/百万 tokens', '20,000 tokens/张', '0.2 元/张'],
  ])}<h4>视频生成</h4>${table(['模型名称', '生成功能', '分辨率', 'Token 单价', 'Token 用量', '折合参考费用'], [
    ['WAND-Vega-Video-1.0-Lite', '文 / 图生视频', '768P', '10元/百万 tokens', '37500 tokens/秒', '0.375元/秒'],
  ])}`;
  const snap = source('prices').snapshot(html);
  assert.match(snap, /0\.15 元\/张/);
  assert.match(snap, /20,000 tokens\/张 \| 0\.2 元\/张/, 'the 4K continuation row');
  assert.match(snap, /0\.375元\/秒/);
  assert.match(snap, /Kling-Image-v3 \| 文生图/, 'resold models are carried as TokenHub routes, so their prices are watched too');
  assert.deepEqual(source('prices').extract(html), ['Hy-Image-3.5-preview', 'Kling-Image-v3', 'WAND-Vega-Video-1.0-Lite']);
});

test('only retired TokenHub versions and its 3D resales are skipped by pattern', () => {
  const patterns = def.acknowledged.filter((a) => a.pattern);
  const skipped = (id) => patterns.some((a) => a.pattern.test(id));
  for (const id of ['kl-video-v3', 'vd-video-q2-pro', 'tripo-3d-p2', 'rodin-gen-3d-2.5', 'hi3d-3.0']) assert.ok(skipped(id), id);
  for (const id of ['kling-video-v4', 'vidu-video-q4-preview', 'seedream-image-v5.0-pro', 'minimax-video-h3', 'pixverse-video-c1', 'magi-video-v2', 'hy-3d-3.6']) {
    assert.ok(!skipped(id), `${id} is a route to carry, not a skip`);
  }
});

// YT-Video-2.0 ended on 2026-09-30 and stayed on the model list and the price
// page for months; only the notice said so.
test('the notices kept are the ones about image, video and 3D models', () => {
  const notices = table(['公告标题', '发布日期'], [
    ['【大模型服务平台 TokenHub】关于 Hy3D 旧版接口下线的通知', '2026-12-11'],
    ['【大模型服务平台 TokenHub】关于腾讯云 MiniMax-M2.7 模型下线及切换升级的通知', '2026-10-16'],
    ['【大模型服务平台 TokenHub】 关于腾讯云 HY & YT 系列部分视频生成模型下线及计费调整的通知', '2026-08-26'],
  ]);
  assert.equal(
    source('notices').snapshot(notices),
    '【大模型服务平台 TokenHub】关于 Hy3D 旧版接口下线的通知 | 2026-12-11\n【大模型服务平台 TokenHub】 关于腾讯云 HY & YT 系列部分视频生成模型下线及计费调整的通知 | 2026-08-26\n',
  );
  assert.throws(() => source('notices').extract(table(['公告标题', '发布日期'], [['服务条款更新通知', '2026-05-28']])), /no notice names/);
});

test("a one-model guide's id is its `model` row's default", () => {
  const guide = (cell) => `<h2>接口文档</h2><h3>提交任务</h3>${table(['参数名称', '必选', '类型', '参数描述'], [['model', '是', 'string', cell], ['prompt', '否', 'string', '3d 内容的描述']])}<h2>数据结构</h2>${table(['参数名称', '类型'], [['type', 'string']])}`;
  assert.deepEqual(source('hy-3d').extract(guide('混元生3d 模型名称，默认为 hy-3d-3.6。 示例值：hy-3d-3.6')), ['hy-3d-3.6']);
  assert.match(source('hy-3d').snapshot(guide('模型名称，默认为 hy-3d-3.6。')), /3d 内容的描述/);
  assert.throws(() => source('hy-3d').extract(guide('模型名称')), /默认为/);
});
