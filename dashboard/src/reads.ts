// The lists, asked for by the names their pages' addresses have, which are the API's own; a filter left open is ''. A row
// has more than the SDK's type of it says until that is generated again: what it has beyond is declared here.
import type {
  ApiKeyInfo, AuditLogEntry, EntityLimits, Generation, GetLogsOptions, ListAuditLogOptions, ListGenerationsOptions, PaginatedResponse, RequestLog, SpendFilterOptions, SpendGroupBy,
  SpendLogEntry, SpendReportResponse, SpendReportRow,
} from '@litegen/sdk';
import type { Asked } from './query';
import { client, clientHere } from './sdk-client';

/** Who made a request and for whom, by id and, where the reader may know it, by name. */
interface Made {
  key_id?: string | null;
  key_name?: string | null;
  user_id?: string | null;
  user_email?: string | null;
  end_user?: string | null;
  tags?: string[];
}

/** A request, as the request log lists it. */
export type LoggedRequest = RequestLog & Made;
/** The same as the spend log lists it: the whole organization's, or for a hosted gateway's operator everybody's. */
type SpentRequest = SpendLogEntry & Made & { error?: string | null; org_name?: string | null; app_name?: string | null };
/** What the list of either has of a request. */
export type RequestRow = LoggedRequest | SpentRequest;

/** `actor_user_id`: the account of a person who did it, signed in or with a key of theirs. */
export type AuditEntry = AuditLogEntry & { actor_user_id?: string | null };

export type SpendRow = SpendReportRow & { name?: string | null };
export type ListedKey = ApiKeyInfo & { last_used_at?: string | null; owner?: { user_id: string; email: string | null } | null };
export type ListedLimits = EntityLimits;

type Paged = Asked & { page?: number; per_page?: number };

/** The filters of what was spent, as the SDK calls them. */
const spent = ({ from, to, org_id, app_id, key_id, user_id, end_user, model, provider, tag, status }: Asked) => ({
  from, to, orgId: org_id, appId: app_id, keyId: key_id, userId: user_id, endUser: end_user, model, provider, tag, status,
}) as SpendFilterOptions;

export const readLogs = (asked: Paged, signal?: AbortSignal): Promise<PaginatedResponse<LoggedRequest>> => client.logs.list(asked as GetLogsOptions, signal);
export const readGenerations = (asked: Paged, signal?: AbortSignal): Promise<PaginatedResponse<Generation>> => client.generations.list(asked as ListGenerationsOptions, signal);
export const readAudit = (asked: Paged, signal?: AbortSignal): Promise<PaginatedResponse<AuditEntry>> => client.audit.list(asked as ListAuditLogOptions, signal);
export const readSpend = ({ group_by, ...asked }: Asked & { group_by: SpendGroupBy }, signal?: AbortSignal): Promise<Omit<SpendReportResponse, 'data'> & { data: SpendRow[] }> => (
  client.spend.report({ ...spent(asked), groupBy: group_by }, signal));
export const readSpendLog = ({ id, page, per_page, ...asked }: Paged & { id?: string }, signal?: AbortSignal): Promise<PaginatedResponse<SpentRequest>> => (
  client.spend.logs({ ...spent(asked), id, page, perPage: per_page }, signal));

/**
 * A list as a CSV file. When it doesn't hold every row a header of the answer
 * says so, "10000 of 12345", which this client is made to hear.
 */
export async function exportCsv(of: 'logs' | 'audit', asked: Asked): Promise<{ blob: Blob; left: string }> {
  let cut: string | null = null;
  const listening = clientHere({ onResponse: ({ headers }) => { cut = headers.get('x-litegen-truncated'); } });
  const blob = await (of === 'logs' ? listening.logs.exportCsv(asked as GetLogsOptions) : listening.audit.exportCsv(asked as ListAuditLogOptions));
  return { blob, left: cut === null ? '' : `The file holds the newest ${cut} rows. Narrow the dates to export the others.` };
}
