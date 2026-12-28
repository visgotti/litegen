// The Spend page's words, its next questions and its file, kept free of React so it is unit-tested.
import type { SpendGroupBy, SpendReportRow } from '@litegen/sdk';
import { mediaName, shortId } from '../components/requests';
import { calendarDay, hourText } from '../dates';

/** What the report is grouped by, and what else each can be narrowed to. */
export const GROUPS: ReadonlyArray<{ value: SpendGroupBy; label: string }> = [
  { value: 'day', label: 'Day' },
  { value: 'hour', label: 'Hour' },
  { value: 'model', label: 'Model' },
  { value: 'provider', label: 'Provider' },
  { value: 'media_type', label: 'Type' },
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

/** All that is left of an organization that was deleted is its id: whoever reads this report reads every name there is. */
const goneOrg = (id: string) => `a deleted organization (${shortId(id)})`;

/** What a group is called that has an id and no name: it is gone, or not the reader's to know. */
const UNNAMED: Partial<Record<SpendGroupBy, (id: string) => string>> = {
  org: goneOrg, app: id => `application ${shortId(id)}`, key: id => `key ${shortId(id)}`, user: id => `person ${shortId(id)}`,
};

/** What a row is called. Its name comes with it. */
export function labelOf(by: SpendGroupBy, { group, name, deleted }: Pick<SpendReportRow, 'group' | 'name' | 'deleted'>, locale?: string): string {
  if (deleted) return 'deleted applications';
  if (group == null) return NONE[by] ?? '(none)';
  if (by === 'day') return calendarDay(group, undefined, locale);
  if (by === 'hour') return hourText(group, undefined, locale);
  if (by === 'media_type') return mediaName(group);
  if (by === 'end_user') return name ? `${group} (${name})` : group;
  return name ?? UNNAMED[by]?.(group) ?? group;
}

/** Whose a row is, in the report over every organization; '' in one of a single organization. */
export const organizationOf = ({ org_id, org_name }: SpendReportRow): string => (org_id ? org_name ?? goneOrg(org_id) : '');

/** What tells a row from the others: two organizations may have an end user of the same id, and what had no key isn't what deleted applications came to. */
export const rowId = ({ org_id, group, deleted }: SpendReportRow): string => JSON.stringify([org_id, group, deleted]);

const HOUR_MS = 3_600_000;
const DAY_MS = 24 * HOUR_MS;

/** The hour that begins at `iso`, by its first and its last moment. */
function hourOf(iso: string): { from: string; to: string } {
  const start = Date.parse(iso);
  return { from: new Date(start).toISOString(), to: new Date(start + HOUR_MS - 1).toISOString() };
}

/** What to ask for to see one row's requests alone, in its own organization; null when they can't be asked for. */
export function filterOf(by: SpendGroupBy, { group, org_id }: Pick<SpendReportRow, 'group' | 'org_id'>): Record<string, string> | null {
  if (group == null) return null;
  if (by === 'day') return { from: group, to: group };
  if (by === 'hour') return hourOf(group);
  const name = FILTER[by];
  return name ? { ...(org_id && { org_id }), [name]: group } : null;
}

/** From when to when is asked for: days of the report's calendar, or moments (`2026-12-26T09:00:00.000Z`), as one hour has them. */
interface Range { from: string; to: string }
const dayOf = (bound: string) => bound.slice(0, 10);

/** The days from `first` to `last`, as far as they are within what is asked for already. */
export function withinDays({ from, to }: Range, first: string, last: string): Range {
  return { from: from && dayOf(from) >= first ? from : first, to: to && dayOf(to) <= last ? to : last };
}

/** The whole days of what is asked for. */
export const wholeDays = ({ from, to }: Range): Range => ({ from: dayOf(from), to: dayOf(to) });

/** What is asked for that is less than whole days, which the fields have alone; null for whole days. */
export function timesOf({ from, to }: Range, now?: Date, locale?: string): { label: string; text: string } | null {
  const said = (bound: string) => (bound === dayOf(bound) ? '' : hourText(bound, now, locale));
  const [since, until] = [said(from), said(to)];
  if (!since || !until) return since ? { label: 'Since', text: since } : until ? { label: 'Until', text: until } : null;
  return hourOf(from).to === to ? { label: 'Hour', text: since } : { label: 'Time', text: `${since} – ${until}` };
}

/** What one asks next of a group that was pressed: its models, then its keys, then its days, of those not settled yet. */
export function nextGroup(pressed: SpendGroupBy, applied: Record<string, string | undefined>): SpendGroupBy {
  const wanted: SpendGroupBy[] = pressed === 'app' || pressed === 'model' ? ['key', 'model'] : ['model', 'key'];
  const open = wanted.find(by => !applied[FILTER[by]!]);
  if (open) return open;
  const { from = '', to = '' } = applied;
  return from && dayOf(from) === dayOf(to) ? 'hour' : 'day';
}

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

/**
 * A text in a CSV file: quoted where it must be, and never a formula a spreadsheet would run. Keys and end users are
 * named by whoever makes them. A cell begins behind a tab and a line break too, and where semicolons part them, as in
 * much of Europe, behind each of those.
 */
function cell(text: string): string {
  const safe = text.replace(/(^|[;\t\r\n])(?=[=+\-@])/g, "$1'");
  return /[",\r\n]/.test(safe) ? `"${safe.replaceAll('"', '""')}"` : safe;
}

/** The report as a CSV file: every group, with its id and its name, and over every organization with whose it is. */
export function reportCsv(by: SpendGroupBy, rows: readonly SpendReportRow[]): string {
  const everywhere = rows.some(r => r.org_id);
  const whose = (r: SpendReportRow) => (everywhere ? [cell(r.org_id ?? ''), cell(r.org_name ?? '')] : []);
  const lines = rows.map(r => [cell(r.group ?? ''), cell(r.name ?? (r.deleted ? labelOf(by, r) : '')), ...whose(r), r.requests, r.failed_requests, Number(r.cost_usd.toPrecision(12))]);
  return [[by, 'name', ...(everywhere ? ['org_id', 'org_name'] : []), 'requests', 'failed_requests', 'cost_usd'], ...lines].map(line => `${line.join(',')}\r\n`).join('');
}
