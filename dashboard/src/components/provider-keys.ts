// An organization's own keys for one vendor, as the Providers page's form
// holds them, kept free of React so it is unit-tested. Several keys share the
// calls by weight.
import type { CredentialFieldSpec } from '@litegen/sdk';
import { wholeIn } from '../numbers';

/** One key as typed: a value per field the vendor needs, and its weight. */
export interface KeyRow { values: Record<string, string>; weight: string }

export const blankRow = (): KeyRow => ({ values: {}, weight: '1' });

export interface KeyRows {
  /** What to send. */
  entries?: Array<Record<string, unknown>>;
  /** Why it can't be sent. */
  error?: string;
  /** The fields still to fill in, as `row:field`. */
  missing: ReadonlySet<string>;
}

/** The settings beside the keys as the API takes them: what the form shows, less what is blank. */
export const settingsOf = (settings: readonly CredentialFieldSpec[], shown: Record<string, string>): Record<string, string> =>
  Object.fromEntries(settings.map(f => [f.key, (shown[f.key] ?? '').trim()]).filter(([, value]) => value));

/** The rows as the API takes them. One with nothing typed is left out; one half filled in is pointed at, never dropped. */
export function keyRows(fields: readonly CredentialFieldSpec[], rows: readonly KeyRow[]): KeyRows {
  const typed = (row: KeyRow, f: CredentialFieldSpec) => (row.values[f.key] ?? '').trim();
  const missing = new Set<string>();
  const entries: Array<Record<string, unknown>> = [];
  let weightError = '';
  rows.forEach((row, i) => {
    const blank = fields.every(f => !typed(row, f));
    // With every row blank, the first one is the one to fill in.
    if (blank && (i > 0 || rows.some(r => fields.some(f => typed(r, f))))) return;
    fields.forEach(f => { if (!f.optional && !typed(row, f)) missing.add(`${i}:${f.key}`); });
    const weight = wholeIn(row.weight, 'Weight', { min: 1 });
    if (typeof weight === 'string') weightError = weight;
    entries.push({ ...Object.fromEntries(fields.filter(f => typed(row, f)).map(f => [f.key, typed(row, f)])), weight: weight ?? 1 });
  });
  if (missing.size > 0) {
    const names = [...missing].map(at => {
      const [row, key] = at.split(':');
      const label = fields.find(f => f.key === key)!.label;
      return rows.length > 1 ? `${label} of key ${Number(row) + 1}` : label;
    });
    return { error: `Fill in ${names.join(', ')}.`, missing };
  }
  return weightError ? { error: weightError, missing } : { entries, missing };
}
