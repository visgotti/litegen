// The Spend page's words, its next questions and its file, kept free of React so it is unit-tested.
import type { SpendGroupBy } from '@litegen/sdk';
import { shortId } from '../components/requests';
import type { SpendRow } from '../reads';

/** What the report is grouped by, and what else each can be narrowed to. */
export const GROUPS: ReadonlyArray<{ value: SpendGroupBy; label: string }> = [
  { value: 'day', label: 'Day' },
  { value: 'hour', label: 'Hour' },
  { value: 'model', label: 'Model' },
  { value: 'provider', label: 'Provider' },
  { value: 'media_type', label: 'Media type' },
  { value: 'app', label: 'Application' },
  { value: 'key', label: 'API key' },
  { value: 'user', label: 'Person' },
  { value: 'end_user', label: 'End user' },
  { value: 'tag', label: 'Tag' },
  { value: 'status', label: 'Status' },
];

/** The filter that asks for one group alone, where the API has one. */
const FILTER: Partial<Record<SpendGroupBy, string>> = {
  org: 'org_id', app: 'app_id', key: 'key_id', user: 'user_id', end_user: 'end_user', tag: 'tag', model: 'model', provider: 'provider', status: 'status',
};

/** For the requests that have none. */
const NONE: Partial<Record<SpendGroupBy, string>> = {
  key: 'no key: signed in, or the master key',
  user: 'nobody: the master key, or a key of the organization',
  end_user: 'for no end user',
};

/** What a row is called. Its name comes with it; without one, it is gone or not the reader's to know. */
export function labelOf(by: SpendGroupBy, { group, name }: Pick<SpendRow, 'group' | 'name'>): string {
  if (group == null) return NONE[by] ?? '(none)';
  if (by === 'hour') return group.slice(0, 16).replace('T', ' ');
  if (by === 'end_user') return name ? `${group} (${name})` : group;
  if (name) return name;
  if (by === 'key') return `key ${shortId(group)}`;
  return by === 'user' ? `person ${shortId(group)}` : group;
}

/** What to ask for to see one group alone; null when it can't be asked for. */
export function filterOf(by: SpendGroupBy, group: string): Record<string, string> | null {
  if (by === 'day') return { from: group, to: group };
  const name = FILTER[by];
  return name ? { [name]: group } : null;
}

/** What one asks next of a group that was pressed: its models, then its keys, then its days, of those not settled yet. */
export function nextGroup(pressed: SpendGroupBy, applied: Record<string, string | undefined>): SpendGroupBy {
  const wanted: SpendGroupBy[] = pressed === 'app' || pressed === 'model' ? ['key', 'model'] : ['model', 'key'];
  const open = wanted.find(by => !applied[FILTER[by]!]);
  if (open) return open;
  return applied.from && applied.from === applied.to ? 'hour' : 'day';
}

const DAY_MS = 86_400_000;

/** `YYYY-MM-DD` for `daysAgo` days before `now` (UTC). */
export function isoDay(daysAgo = 0, now: Date = new Date()): string {
  return new Date(now.getTime() - daysAgo * DAY_MS).toISOString().slice(0, 10);
}

/** The times people ask for, by their first and last day. */
export function rangesOf(now: Date = new Date()): { label: string; from: string; to: string }[] {
  const today = isoDay(0, now);
  const monthStart = `${today.slice(0, 7)}-01`;
  const lastMonthEnd = isoDay(1, new Date(monthStart));
  return [
    { label: 'Last 7 days', from: isoDay(6, now), to: today },
    { label: 'Last 30 days', from: isoDay(29, now), to: today },
    { label: 'This month', from: monthStart, to: today },
    { label: 'Last month', from: `${lastMonthEnd.slice(0, 7)}-01`, to: lastMonthEnd },
  ];
}

/** A text in a CSV file: quoted where it must be, and never a formula a spreadsheet would run. Keys and end users are named by whoever makes them. */
function cell(text: string): string {
  const safe = /^[=+\-@\t\r]/.test(text) ? `'${text}` : text;
  return /[",\r\n]/.test(safe) ? `"${safe.replaceAll('"', '""')}"` : safe;
}

/** The report as a CSV file: every group, with its id and its name. */
export function reportCsv(by: SpendGroupBy, rows: readonly SpendRow[]): string {
  const lines = rows.map(r => [cell(r.group ?? ''), cell(r.name ?? ''), r.requests, r.failed_requests, Number(r.cost_usd.toPrecision(12))]);
  return [[by, 'name', 'requests', 'failed_requests', 'cost_usd'], ...lines].map(line => `${line.join(',')}\r\n`).join('');
}
