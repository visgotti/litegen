import { useState } from 'react';
import { useAction } from '../hooks/useAction';
import { useLoad } from '../hooks/useLoad';
import { redeliverRowIds } from '../pages/key-deliveries';
import { client } from '../sdk-client';
import ErrorBanner from './ErrorBanner';
import Pager from './Pager';
import Table from './Table';
import When from './When';

const PER_PAGE = 20;

/** What was sent to a key's webhook, newest first, and sending one of them again. */
export default function KeyDeliveries({ keyId, canRedeliver }: { keyId: string; canRedeliver: boolean }) {
  const [page, setPage] = useState(1);
  const list = useLoad(`page:${page}`, signal => client.keys.listWebhookDeliveries(keyId, { page, per_page: PER_PAGE }, signal));
  const again = useAction();
  // What the last delivery sent again came to: said beside its own button.
  const [asked, setAsked] = useState<{ id: string; status: string } | null>(null);

  const redeliver = async (id: string) => {
    setAsked({ id, status: '' });
    const sent = await again.run(async () => {
      const { status } = await client.keys.redeliverWebhookDelivery(keyId, id);
      setAsked({ id, status });
    }, { on: id });
    if (sent) list.reload();
  };

  const rows = list.data?.data ?? [];
  const offered = redeliverRowIds(rows);
  return (
    <div className="nested" data-testid={`key-deliveries-panel-${keyId}`}>
      <strong>Webhook deliveries</strong>
      <ErrorBanner intoView={!list.data} error={list.error} testid={`key-deliveries-error-${keyId}`} onRetry={list.reload} />
      {list.loading && <div className="muted">Loading…</div>}
      {list.data && (
        <Table stacks rows={rows} idOf={d => d.id} rowTestid={d => `delivery-row-${d.id}`} busy={list.pending} empty="No deliveries yet. The first comes when a job this key asked for ends."
          columns={[
            { head: 'Time', cell: d => <><When at={d.created_at} /><div className="muted small">try {d.attempt_number}</div></> },
            { head: 'Answer', className: 'nowrap', cell: d => <><span className={`badge ${d.success ? 'healthy' : 'unhealthy'}`}>{d.success ? 'success' : 'failed'}</span> <span className="mono">{d.status_code ?? ''}</span></> },
            { head: 'Response', share: 100, cell: d => { const said = d.response_body || d.error_message || ''; return <span title={said || undefined}>{said || '—'}</span>; } },
            canRedeliver && {
              head: 'Delivery',
              acts: true,
              cell: d => d.delivery_id && offered.has(d.id) && (
                <span className="row-actions">
                  <button type="button" className="btn btn-small" data-testid={`delivery-redeliver-${d.delivery_id}`} disabled={again.busy}
                    title="Send this delivery again, under its delivery id" onClick={() => void redeliver(d.delivery_id!)}>
                    Redeliver
                  </button>
                  {asked?.id === d.delivery_id && !again.busy && (
                    <span className={again.error ? 'said-no' : 'said-yes'} data-testid={`delivery-redeliver-result-${d.delivery_id}`}>
                      {again.error || `Sent again: ${asked.status}`}
                    </span>
                  )}
                </span>
              ),
            },
          ]} />
      )}
      {list.data && <Pager testid="deliveries" page={page} pages={list.data.total_pages} onPage={setPage} />}
    </div>
  );
}
