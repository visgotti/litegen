// workflow.mjs: reads a file of .github/workflows, without a package, so that a fresh checkout can run
// CI's jobs. It knows the part of YAML that those files are written in (maps, lists, quoted and plain
// words, `|` and `>-` texts, `[a, b]`), and stops at anything else instead of reading it wrong.
// Every value is text, as GitHub's own expressions compare them.
import { readFileSync } from 'node:fs';
import { basename } from 'node:path';

export function readWorkflow(path) {
  const lines = readFileSync(path, 'utf8').split('\n');
  let at = 0;
  const fail = (why) => { throw new Error(`${basename(path)}:${at + 1}: ${why}: ${lines[at]?.trim().slice(0, 60)}`); };
  const indentOf = (line) => line.length - line.trimStart().length;
  /** The next line that says something; false at the end. */
  const next = () => {
    while (at < lines.length && /^\s*(#.*)?$/.test(lines[at])) at += 1;
    if (at < lines.length && /^ *\t/.test(lines[at])) fail('a tab');
    return at < lines.length;
  };

  const KEY = /^("[^"]*"|'[^']*'|[^\s'"#[{&*!|>%@`-][^:#]*?):(?: +(.*))?$/;
  const word = (text) => {
    const quoted = /^("(?:[^"\\]|\\.)*"|'(?:[^']|'')*')(?: +#.*)?$/.exec(text);
    if (quoted) return quoted[1][0] === '"' ? JSON.parse(quoted[1]) : quoted[1].slice(1, -1).replaceAll("''", "'");
    const plain = text.replace(/(^| +)#.*$/, '');
    if (plain === '{}') return {};
    const list = /^\[(.*)\]$/.exec(plain);
    if (list) return list[1].trim() ? list[1].split(/, */).map((item) => word(item.trim())) : [];
    if (/^["'&*!|>%@`[{]/.test(plain)) fail('not known to scripts/ci/workflow.mjs');
    return plain;
  };
  /** A text of several lines, from the one after its `|` or `>`. */
  const text = (header, indent) => {
    const how = /^([|>])(-?)$/.exec(header.replace(/ +#.*$/, '')) ?? fail('not known to scripts/ci/workflow.mjs');
    const body = [];
    let own = 0;
    for (at += 1; at < lines.length; at += 1) {
      const line = lines[at];
      if (line.trim() && indentOf(line) <= indent) break;
      own ||= line.trim() && indentOf(line);
      body.push(line.slice(own));
    }
    while (body.length && !body.at(-1).trim()) body.pop();
    if (how[1] === '|') return body.join('\n') + (how[2] ? '' : '\n');
    return body.map((line) => line.trim()).join(' ').replace(/ {2,}/g, '\n');
  };
  const node = (indent) => (lines[at].slice(indent).startsWith('- ') ? list(indent) : map(indent));
  const map = (indent) => {
    const out = {};
    while (next() && indentOf(lines[at]) === indent) {
      const [, name, rest] = KEY.exec(lines[at].slice(indent)) ?? fail('no `name: value`');
      const key = word(name);
      const value = rest?.replace(/^#.*$/, '');
      if (/^[|>]/.test(value ?? '')) { out[key] = text(value, indent); continue; }
      if (value) { out[key] = word(value); at += 1; continue; }
      at += 1;
      const more = next() && (indentOf(lines[at]) > indent || (indentOf(lines[at]) === indent && lines[at].slice(indent).startsWith('- ')));
      out[key] = more ? node(indentOf(lines[at])) : '';
    }
    if (at < lines.length && indentOf(lines[at]) > indent) fail('further in than the line before it');
    return out;
  };
  const list = (indent) => {
    const out = [];
    while (next() && indentOf(lines[at]) === indent && lines[at].slice(indent).startsWith('- ')) {
      const item = lines[at].slice(indent + 2);
      if (KEY.test(item)) {
        lines[at] = ' '.repeat(indent + 2) + item;
        out.push(map(indent + 2));
      } else {
        out.push(word(item));
        at += 1;
      }
    }
    return out;
  };
  const all = next() ? map(indentOf(lines[at])) : {};
  if (next()) fail('not known to scripts/ci/workflow.mjs');
  return all;
}
