/**
 * The reference's search. A row is found when every word of the query is
 * somewhere in what it says of itself, whatever their order: "kling 4k",
 * "openai image", "text to video".
 */
import type { ModelEntry } from '../config/models.generated';
import type { Endpoint, TagGroup } from './openapi';

/** A text as it is compared: small letters without accents, and blanks for what stands between the words of an id or a badge. */
function plain(text: string): string {
  return text
    .toLowerCase()
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .replace(/[\s→_\-/.:]+/g, ' ');
}

/** What a badge writes as an arrow, `text→video`, somebody types as a word. */
const ARROWS = new Set(['to', 'a']);

/** Tells whether a row's text ({@link modelText}, {@link endpointText}) has every word of `query`. */
export function finder(query: string): (text: string) => boolean {
  const words = plain(query).split(' ').filter((word) => word && !ARROWS.has(word));
  return (text) => words.every((word) => text.includes(word));
}

/** What a model's row can be found by: its id, its name, its vendor's, what it does, its tags. */
export function modelText(m: ModelEntry, brand: string | undefined, t: (key: string) => string): string {
  const does = m.modalities.map((key) => t(`modality.${key}`));
  return plain([m.id, m.displayName, brand ?? '', m.output === 'model3d' ? '3d' : m.output, m.task, ...does, ...m.tags].join(' '));
}

/** What people call what is meant by a word of an operation's name: `generate_video` creates one, and `get_video_status` asks how a job is doing. */
const ALSO_CALLED: Record<string, string> = { generate: 'create make', status: 'job' };

/** What an operation's row can be found by: its name, where it is, what it says, what its group is for, and the names of what it takes. */
export function endpointText(e: Endpoint, group: TagGroup): string {
  const names = (fields: Endpoint['bodyFields'] = []): string[] => fields.flatMap((f) => [f.name, ...names(f.fields)]);
  const called = e.id.split('_').flatMap((word) => [word, ALSO_CALLED[word] ?? '']);
  return plain([e.method, e.path, ...called, e.title, e.text ?? '', group.name, group.description ?? '', ...e.params.map((p) => p.name), ...names(e.bodyFields)].join(' '));
}
