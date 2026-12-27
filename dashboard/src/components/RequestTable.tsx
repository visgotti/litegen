import type { ReactNode } from 'react';
import { tookText } from '../dates';
import { formatCost } from '../money';
import type { RequestRow } from '../reads';
import Table from './Table';
import When from './When';
import { madeBy, mediaName } from './requests';

/** Requests, newest first, each in full once its row is pressed: whose it was, for whom, what became of it and what it cost. */
export default function RequestTable({ testid, rows, busy, empty, onOpen, place }: {
  testid: string;
  rows: readonly RequestRow[];
  busy?: boolean;
  empty: ReactNode;
  onOpen: (row: RequestRow) => void;
  /** For a list of more than one organization's or application's: which one each was made in, over who made it. */
  place?: { head: string; of: (row: RequestRow) => string };
}) {
  const forWhom = (r: RequestRow) => [r.end_user && `for ${r.end_user}`, r.tags?.join(', ')].filter(Boolean).join(' · ');
  return (
    <Table testid={testid} rows={rows} idOf={r => r.id} rowTestid={r => `${testid}-row-${r.id}`} busy={busy} empty={empty} emptyTestid={`${testid}-empty`}
      opens={{ onPress: onOpen, label: r => `Open the request of ${new Date(r.created_at).toLocaleString()}`, testid: r => `${testid}-open-${r.id}` }}
      columns={[
        { head: 'Time', cell: r => <When at={r.created_at} /> },
        {
          head: 'Status',
          cell: r => (
            <>
              <span className={`badge ${r.status}`}>{r.status}</span>{' '}
              {r.cache_hit && <span className="badge" data-testid={`${testid}-cache-hit-${r.id}`}>cache hit</span>}
            </>
          ),
        },
        {
          head: 'Model',
          share: 30,
          cell: r => <><code title={r.model}>{r.model}</code><span className="mg-muted mg-small">{mediaName(r.media_type)} · {r.provider}</span></>,
        },
        {
          head: place?.head ?? 'By',
          share: 25,
          cell: r => {
            const [first, more] = place ? [place.of(r), [madeBy(r), forWhom(r)].filter(Boolean).join(' · ')] : [madeBy(r), forWhom(r)];
            return <><span title={first}>{first}</span>{more && <span className="mg-muted mg-small" title={more}>{more}</span>}</>;
          },
        },
        { head: 'Cost', className: 'nowrap', cell: r => formatCost(r.cost_usd) },
        { head: 'Took', className: 'nowrap', cell: r => tookText(r.latency_ms) },
        { head: 'Error', share: 25, cell: r => <span title={r.error || undefined}>{r.error || ('left_out' in r && r.left_out?.includes('error') ? 'large: open to see' : '—')}</span> },
      ]} />
  );
}
