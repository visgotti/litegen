/**
 * The marks in the API document's texts (`code`, *stress*, `- ` lists, blank
 * lines between paragraphs, the names of guides), read into pieces to be drawn.
 * A text is drawn from its pieces, never set as HTML: what it holds can't become
 * part of the page.
 */

/** `guide`: the path of one of docs/'s pages in the repository, as the text names it. */
export interface Piece {
  kind: 'text' | 'code' | 'strong' | 'em' | 'guide';
  text: string;
}

export type Block = { kind: 'p'; pieces: Piece[] } | { kind: 'ul'; items: Piece[][] };

const MARKS = /`([^`]+)`|\*\*(.+?)\*\*|\*([^*\s](?:[^*]*[^*\s])?)\*|(docs\/[\w/-]+\.md(?:#[\w-]+)?)/g;

/** One paragraph's or item's text, its line breaks taken as blanks. */
export function piecesOf(raw: string): Piece[] {
  const text = raw.replace(/\s*\n\s*/g, ' ').trim();
  const out: Piece[] = [];
  let at = 0;
  for (const m of text.matchAll(MARKS)) {
    if (m.index > at) out.push({ kind: 'text', text: text.slice(at, m.index) });
    const [whole, code, strong, em, guide] = m;
    if (code !== undefined) out.push({ kind: 'code', text: code });
    else if (strong !== undefined) out.push(...piecesOf(strong).map((p) => (p.kind === 'text' ? { ...p, kind: 'strong' as const } : p)));
    else if (em !== undefined) out.push({ kind: 'em', text: em });
    else out.push({ kind: 'guide', text: guide });
    at = m.index + whole.length;
  }
  if (at < text.length) out.push({ kind: 'text', text: text.slice(at) });
  return out;
}

export function blocksOf(text: string): Block[] {
  const blocks: Block[] = [];
  for (const part of text.split(/\n[ \t]*\n/)) {
    // A list's lines begin with "- ", and a line set in belongs to the item before it.
    const lines: { item: boolean; text: string }[] = [];
    for (const line of part.split('\n')) {
      const last = lines.at(-1);
      if (/^\s*- /.test(line)) lines.push({ item: true, text: line.replace(/^\s*- /, '') });
      else if (last && last.item === /^\s/.test(line)) last.text += `\n${line}`;
      else if (line.trim()) lines.push({ item: false, text: line });
    }
    for (const { item, text: said } of lines) {
      const last = blocks.at(-1);
      if (!item) blocks.push({ kind: 'p', pieces: piecesOf(said) });
      else if (last?.kind === 'ul') last.items.push(piecesOf(said));
      else blocks.push({ kind: 'ul', items: [piecesOf(said)] });
    }
  }
  return blocks;
}
