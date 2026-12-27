/**
 * What the site writes can be read: every colour of a text has 4.5 to 1 or more
 * against what it stands on (WCAG 2.2, 1.4.3), by the numbers of the style sheets.
 */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = (path) => readFileSync(new URL(`../src/${path}`, import.meta.url), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
const globals = read('styles/globals.css');
const vars = Object.fromEntries([...globals.matchAll(/^\s*(--[\w-]+):\s*([^;]+);/gm)].map(([, name, value]) => [name, value.trim()]));

const rgb = (hex) => (hex.length === 4 ? hex.slice(1).split('').map((c) => c + c) : hex.slice(1).match(/../g)).map((h) => parseInt(h, 16));
/** A colour as the sheets write one: a number, a variable, or a mix of two. */
function colour(value) {
  const said = value.trim();
  if (said.startsWith('#')) return rgb(said);
  const variable = /^var\((--[\w-]+)\)$/.exec(said);
  if (variable) return colour(vars[variable[1]]);
  const [, a, share, b] = /^color-mix\(in srgb, (.+?) (\d+)%, (.+)\)$/.exec(said) ?? assert.fail(`a colour this test can't read: ${said}`);
  const [one, other] = [colour(a), colour(b)];
  return one.map((c, i) => (c * share + other[i] * (100 - share)) / 100);
}
const luminance = (c) => c.map((v) => v / 255).map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)).reduce((sum, v, i) => sum + v * [0.2126, 0.7152, 0.0722][i], 0);
const contrast = (a, b) => {
  const [light, dark] = [luminance(colour(a)), luminance(colour(b))].sort((x, y) => y - x);
  return (light + 0.05) / (dark + 0.05);
};
const readable = (what, text, ground) => assert.ok(contrast(text, ground) >= 4.5, `${what}: ${text} on ${ground} is ${contrast(text, ground).toFixed(2)} to 1`);

/** The declarations of one class of a module. */
const rule = (path, selector) => {
  const [, body] = new RegExp(`(?:^|[},]\\s*)${selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\s*(?:,[^{]*)?\\{([^}]*)\\}`, 'm').exec(read(path)) ?? assert.fail(`no ${selector} in ${path}`);
  return Object.fromEntries([...body.matchAll(/([\w-]+):\s*([^;]+);/g)].map(([, name, value]) => [name, value.trim()]));
};

test('the colours for text can be read on every surface', () => {
  for (const text of ['--text', '--muted', '--muted-2', '--accent', '--accent-2-text']) {
    for (const ground of ['--bg', '--surface', '--surface-2']) readable(text, `var(${text})`, `var(${ground})`);
  }
});

test('the purple of the logo writes nothing: it is a ground and a border', () => {
  const sheets = ['ApiReference', 'ModelsReference', 'SdkUsage', 'CodeBlock', 'Nav', 'Footer', 'Hero', 'Quickstart', 'RestGuide', 'Features', 'Providers', 'InfraFlow', 'SocialProof'];
  const written = sheets.flatMap((name) => [...read(`components/${name}.module.css`).matchAll(/(?:^|[\s;{])color:\s*(var\(--accent-2\)|#744bf1)/g)].map(() => name));
  assert.deepEqual(written, []);
});

test('so can what stands on a coloured ground: the main button at both ends, and what is chosen', () => {
  const button = rule('styles/globals.css', '.btn-primary');
  const ends = (button.background.startsWith('var(') ? vars[/--[\w-]+/.exec(button.background)[0]] : button.background).match(/#[0-9a-f]{6}|var\([^)]+\)/gi);
  assert.ok(ends.length >= 2, button.background);
  for (const end of ends) readable('.btn-primary', button.color, end);
  const tab = rule('components/SdkUsage.module.css', '.active');
  readable('the language chosen', tab.color, tab.background);
  const chip = rule('components/ModelsReference.module.css', ".kindChip[aria-pressed='true']");
  readable('the kind chosen', chip.color, chip.background);
});

test('so can the comments in a sample', () => {
  readable('a comment', rule('components/CodeBlock.module.css', '.pre :global(.hljs-comment)').color, 'var(--surface)');
});
