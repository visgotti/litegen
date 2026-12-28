// The lists, asked for by the names their pages' addresses have, which are the API's own; a filter left open is ''.
import type {
  AuditLogEntry, Generation, GetLogsOptions, ListAuditLogOptions, ListGenerationsOptions, PaginatedResponse, RequestLog, SpendFilterOptions, SpendGroupBy, SpendLogEntry,
  SpendReportResponse,
} from '@litegen/sdk';
import { statusOf } from './errors';
import type { Asked } from './query';
import { client, clientHere } from './sdk-client';

/** What a list has of a request: the application's own log, or the spend log over all of an organization, or for a hosted gateway's operator over all of them. */
export type RequestRow = RequestLog | SpendLogEntry;

type Paged = Asked & { page?: number; per_page?: number };

/** The filters of what was spent, as the SDK calls them. */
const spent = ({ from, to, org_id, app_id, key_id, user_id, end_user, model, provider, tag, status }: Asked) => ({
  from, to, orgId: org_id, appId: app_id, keyId: key_id, userId: user_id, endUser: end_user, model, provider, tag, status,
}) as SpendFilterOptions;

export const readLogs = (asked: Paged, signal?: AbortSignal): Promise<PaginatedResponse<RequestLog>> => client.logs.list(asked as GetLogsOptions, signal);
export const readGenerations = (asked: Paged, signal?: AbortSignal): Promise<PaginatedResponse<Generation>> => client.generations.list(asked as ListGenerationsOptions, signal);
export const readAudit = (asked: Paged, signal?: AbortSignal): Promise<PaginatedResponse<AuditLogEntry>> => client.audit.list(asked as ListAuditLogOptions, signal);
export const readSpend = ({ group_by, ...asked }: Asked & { group_by: SpendGroupBy }, signal?: AbortSignal): Promise<SpendReportResponse> => (
  client.spend.report({ ...spent(asked), groupBy: group_by }, signal));
export const readSpendLog = ({ id, page, per_page, ...asked }: Paged & { id?: string }, signal?: AbortSignal): Promise<PaginatedResponse<SpendLogEntry>> => (
  client.spend.logs({ ...spent(asked), id, page, perPage: per_page }, signal));

/**
 * One request's row, for whoever finds it. The request log is that of the application one acts in: a link, or the audit
 * log, may lead to a request of another one of the organization's, and the spend log has it. (Asked by an API key, that
 * one keeps to the key's application too.) `everywhere`: for whoever runs a hosted gateway, over every organization.
 */
export async function readRequest(id: string, everywhere: boolean, signal?: AbortSignal): Promise<RequestRow> {
  const inSpend = async () => (await readSpendLog({ id }, signal)).data.at(0);
  if (everywhere) {
    const found = await inSpend();
    if (!found) throw new Error('No organization has a request with this id.');
    return found;
  }
  try {
    return await client.logs.get(id, signal);
  } catch (e) {
    const found = statusOf(e) === 404 ? await inSpend() : undefined;
    if (!found) throw e;
    return found;
  }
}

/** The application a row says it was made in; null where it doesn't, being of the one that one acts in. */
export const appOf = (row: RequestRow | undefined): string | null => (row && 'app_id' in row && row.app_id) || null;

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
