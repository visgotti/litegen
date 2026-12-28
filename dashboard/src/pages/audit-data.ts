// What the Audit page says of an entry, kept free of React so it is unit-tested.
import { shortId } from '../components/requests';
import { queryOf } from '../query';
import type { AuditLogEntry } from '@litegen/sdk';

type Values = Record<string, unknown>;

/** What an entry kept of its target, by its names; null for none, or for what is no list of values. */
function valuesOf(kept: string | null | undefined): Values | null {
  if (!kept) return null;
  try {
    const parsed: unknown = JSON.parse(kept);
    return typeof parsed === 'object' && parsed !== null && !Array.isArray(parsed) ? parsed as Values : null;
  } catch {
    return null;
  }
}

const UUID = /^[0-9a-f]{8}-[0-9a-f-]{27}$/i;
/** Whose id stands behind its organization's: `<org>:<id>`. */
const WITHIN = new Set(['member_limits', 'end_user_limits']);

/** Who acts without an account or a key of their own, as the log and as a page names them. */
export const NOBODYS: Readonly<Record<string, string>> = { 'master-key': 'the master key', system: 'LiteGen itself' };

/** Who did it: an API key by its name (`names`, by id), a person by the address they had then. */
export function doneBy(e: AuditLogEntry, names: Readonly<Record<string, string>>): string {
  if (e.actor_key_id) return names[e.actor_key_id] ?? `key ${shortId(e.actor_key_id)}`;
  return NOBODYS[e.actor_label] ?? e.actor_label;
}

/** What to ask the log for, to see all that they did: a person's account, whose address may be another since. An older entry has the address alone. */
export const actorOf = (e: AuditLogEntry): string => e.actor_key_id ?? e.actor_user_id ?? e.actor_label;

/** The id of what an entry is about. */
export function targetId(e: Pick<AuditLogEntry, 'target_type' | 'target_id'>): string {
  return WITHIN.has(e.target_type) ? e.target_id.slice(e.target_id.indexOf(':') + 1) : e.target_id;
}

/** What it is, in the pages' words. */
const KINDS: Record<string, string> = { api_key: 'API key', app: 'application', org: 'organization' };
export const targetKind = ({ target_type }: Pick<AuditLogEntry, 'target_type'>): string => (
  KINDS[target_type] ?? target_type.split('_').map(word => KINDS[word] ?? word).join(' '));

/** What an entry calls its target, or used to. */
const CALLED = ['name', 'email'];

/** What it is called: as the entry kept it, for what is gone has no other name, else as it is called now (`names`, by id), else its id. */
export function targetName(e: AuditLogEntry, names: Readonly<Record<string, string>>): string {
  const kept = [valuesOf(e.after_json), valuesOf(e.before_json)].flatMap(v => CALLED.map(n => v?.[n])).find(v => typeof v === 'string' && v !== '');
  const id = targetId(e);
  return (kept as string | undefined) ?? names[id] ?? (UUID.test(id) ? shortId(id) : id);
}

/** Where it is shown, if it has a page. */
export function pageOf(e: Pick<AuditLogEntry, 'target_type' | 'target_id'>): string | null {
  const id = targetId(e);
  switch (e.target_type) {
    case 'api_key': return `/keys?${queryOf({ key: id })}`;
    case 'key_limits': return `/budgets?${queryOf({ key: id })}`;
    case 'member_limits': return `/budgets?${queryOf({ member: id })}`;
    case 'org_limits': case 'app_limits': return '/budgets';
    case 'end_user': case 'end_user_limits': return `/end-users?${queryOf({ id })}`;
    case 'generation': return `/logs?${queryOf({ log: id })}`;
    case 'membership': case 'invitation': return '/members';
    case 'application': case 'organization': return '/organization';
    default: return null;
  }
}

/** What nobody set: which one it is, when, and what the gateway keeps for itself. */
const SILENT = new Set([
  'id', 'public_id', 'org_id', 'entity_id', 'entity_type', 'entity_name', 'created_at', 'updated_at',
  'follows_default', 'budget_reset_at', 'soft_budget_alerted_at', 'hard_budget_alerted_at',
]);
/** Nothing to say, of what was made or is gone: what it is called, which stands beside it, a value that isn't there, and nothing spent yet. */
const blank = (name: string, v: unknown) => CALLED.includes(name) || v == null || (name === 'spend_usd' && v === 0);

const said = (v: unknown) => (v == null ? 'none' : typeof v === 'string' ? v : JSON.stringify(v));

/**
 * What changed, value by value: `rpm_limit: 60 → 120`; what something was made with; what it was, when it is gone. An
 * entry with both sides may name something on one of them alone, which was no other before: what it is now is said, and
 * what is only said of before is not.
 */
export function changesOf(e: AuditLogEntry): string {
  if (e.left_out?.length) return 'large: open to see';
  const [before, after] = [valuesOf(e.before_json), valuesOf(e.after_json)];
  const names = [...new Set([...Object.keys(before ?? {}), ...Object.keys(after ?? {})])].filter(n => !SILENT.has(n));
  if (before && after) {
    return names.filter(n => n in after && (n in before ? said(before[n]) !== said(after[n]) : !blank(n, after[n])))
      .map(n => (n in before ? `${n}: ${said(before[n])} → ${said(after[n])}` : `${n}: ${said(after[n])}`)).join(', ');
  }
  const only = after ?? before;
  if (!only) return e.after_json ?? e.before_json ?? '';
  const all = names.filter(n => !blank(n, only[n])).map(n => `${n}: ${said(only[n])}`).join(', ');
  return before && all ? `was ${all}` : all;
}
