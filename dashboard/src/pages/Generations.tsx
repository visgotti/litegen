import { useState, type ReactNode } from 'react';
import { Link } from 'react-router-dom';
import type { Generation } from '@litegen/sdk';
import CopyButton from '../components/CopyButton';
import ErrorBanner from '../components/ErrorBanner';
import FilterBar from '../components/FilterBar';
import GenerationOutput from '../components/GenerationOutput';
import GenerationThumb from '../components/GenerationThumb';
import ListHead from '../components/ListHead';
import OwnOnly from '../components/OwnOnly';
import Pager from '../components/Pager';
import Table, { Apart } from '../components/Table';
import When from '../components/When';
import { useConfirm } from '../components/confirm';
import { POLL_INTERVAL_MS, checkAllDeleted, deleteTarget, filesDeleted, isRunning, promptOf } from '../components/generation-output';
import { MEDIA, STATUSES, keyChoices, mediaName, shortId } from '../components/requests';
import { showToast } from '../components/toast-store';
import { useCan } from '../components/useCan';
import { useTenant } from '../context/tenant';
import { rangeEnd, rangeStart } from '../dates';
import { statusOf } from '../errors';
import { useAction } from '../hooks/useAction';
import { useListFilters } from '../hooks/useListFilters';
import { useLive } from '../hooks/useLive';
import { useLoad } from '../hooks/useLoad';
import { useUsed } from '../hooks/useUsed';
import { formatCost } from '../money';
import { readGenerations } from '../reads';
import { client } from '../sdk-client';

const PER_PAGE = 25;

/** What the application's callers made, newest first; read again while any of it still runs. */
export default function Generations() {
  const can = useCan();
  const { who } = useTenant();
  const mayEither = (what: string) => can(`${what}:any`) || can(`${what}:own`);
  const list = useListFilters(['status', 'media_type', 'model', 'key_id', 'end_user', 'from', 'to']);
  const asked = { ...list.applied, from: rangeStart(list.applied.from), to: rangeEnd(list.applied.to) };
  const live = useLive('generations');
  const made = useLoad(JSON.stringify([asked, list.page]), signal => readGenerations({ ...asked, page: list.page, per_page: PER_PAGE }, signal),
    page => (page?.data.some(g => isRunning(g.status)) ? POLL_INTERVAL_MS : live.again?.()));
  const used = useUsed();
  const keys = useLoad(mayEither('key:read') ? 'keys' : null, signal => client.keys.list(signal));
  const change = useAction();
  const confirm = useConfirm();
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());

  const toggle = (id: string) => setOpen(shown => {
    const next = new Set(shown);
    if (!next.delete(id)) next.add(id);
    return next;
  });

  const act = async (g: Generation, fn: () => Promise<unknown>, done?: string) => {
    await change.run(fn, { done, on: g.id });
    made.reload(); // after a refusal too: the list may be what was out of date
  };
  const cancel = (g: Generation) => act(g, async () => {
    try {
      const { vendor_cancelled } = await client.generations.cancel(g.id);
      showToast(vendor_cancelled ? 'Cancelled, and refunded' : 'Cancelled, and refunded. The vendor did not take the cancel, so the job may still run there.');
    } catch (e) {
      // The routine race: it ended between the last look and the press.
      if (statusOf(e) !== 409) throw e;
      showToast('It finished before the cancel arrived, so there was nothing left to cancel.');
    }
  });
  const revokeLinks = async (g: Generation) => {
    const yes = await confirm({
      title: 'Revoke the links to these files?',
      body: 'Every link litegen signed for this generation’s files until now stops working, wherever it was sent. The files stay, and new links work.',
      action: 'Revoke links',
    });
    if (yes) void act(g, () => client.generations.revokeLinks(g.id), 'Links revoked');
  };
  const deleteFiles = async (g: Generation) => {
    if (await confirm({ title: 'Delete files and prompt?', body: deleteTarget(g.id, null).confirm, action: 'Delete files' })) {
      void act(g, async () => checkAllDeleted(await client.generations.delete(g.id)), 'Files and request deleted');
    }
  };

  // An API key is shown its application's generations, and opens the files of its own; everybody else opens what they see.
  const opensFiles = (g: Generation) => who?.kind === 'person' || !who?.id || who.id === g.key_id;

  const { key_id } = list.applied;
  const choices = keyChoices(keys.data ?? []);
  const byKey = key_id && !choices.some(c => c.value === key_id) ? [...choices, { value: key_id, label: shortId(key_id) }] : choices;

  return (
    <div>
      <ListHead title="Generations" testid="gen" live={live} onRefresh={made.reload} />
      <FilterBar testid="gen" list={list} filters={[
        { name: 'status', label: 'Status', choices: ['processing', ...STATUSES] },
        { name: 'media_type', label: 'Type', choices: MEDIA },
        { name: 'model', label: 'Model', choices: can('org:read') ? used.data?.models ?? [] : undefined },
        byKey.length > 0 && { name: 'key_id', label: 'API key', choices: byKey },
        { name: 'end_user', label: 'End user' },
        { name: 'from', label: 'From', when: true },
        { name: 'to', label: 'To', when: true },
      ]} />
      <OwnOnly all={can('generation:read:any')} what="generations" />
      <ErrorBanner error={used.error} testid="gen-used-error" onRetry={used.reload} />
      <ErrorBanner error={keys.error} testid="gen-keys-error" onRetry={keys.reload} />
      <ErrorBanner error={made.error} testid="gen-error" onRetry={made.reload} />
      <ErrorBanner error={change.error} testid="gen-action-error" />
      {made.loading && <div className="loading">Loading generations…</div>}
      {made.data && (
        <>
          <Table testid="gen-table" rows={made.data.data} idOf={g => g.id} rowTestid={g => `gen-row-${g.id}`} busy={made.pending}
            empty={Object.values(list.applied).some(Boolean) ? 'No generation matches these filters.' : list.page > 1 ? 'No generations on this page.' : 'No generations yet'}
            opens={{ onPress: g => toggle(g.id), label: g => `Details of ${g.id}`, testid: g => `gen-expand-${g.id}`, expanded: g => open.has(g.id) }}
            columns={[
              { head: 'Preview', cell: g => <span className="gen-preview"><span aria-hidden>{open.has(g.id) ? '▼' : '▶'}</span><GenerationThumb g={g} small={opensFiles(g)} /></span> },
              {
                head: 'Prompt',
                share: 55,
                cell: g => (
                  <>
                    <span title={promptOf(g) || undefined}>{promptOf(g) || <span className="mg-muted">{g.left_out?.length ? 'a long one: open to see' : 'no prompt'}</span>}</span>
                    {g.status === 'failed' && g.error_message && <span className="said-no" title={g.error_message}>{g.error_message}</span>}
                  </>
                ),
              },
              { head: 'Model', share: 35, cell: g => <><code title={g.model}>{g.model}</code><span className="mg-muted mg-small">{mediaName(g.media_type)} · {g.provider}</span></> },
              { head: 'Status', cell: g => <span className={`status-badge ${g.status}`} data-testid={`gen-status-${g.id}`}>{g.status}</span> },
              { head: 'Cost', className: 'nowrap', cell: g => formatCost(g.cost_usd) },
              { head: 'Created', cell: g => <When at={g.created_at} /> },
              mayEither('generation:cancel') && made.data.data.some(g => isRunning(g.status)) && {
                head: 'Actions',
                cell: g => isRunning(g.status) && (
                  <Apart>
                    <button type="button" className="btn btn-danger btn-small" data-testid={`gen-cancel-${g.id}`} disabled={change.busy} onClick={() => void cancel(g)}>
                      {change.busyOn === g.id ? 'Cancelling…' : 'Cancel'}
                    </button>
                  </Apart>
                ),
              },
            ]}
            detail={g => (
              <div data-testid={`gen-detail-${g.id}`}>
                <InFull row={g}>
                  <Link className="btn btn-secondary btn-small" data-testid={`gen-log-${g.id}`} to={`/logs?log=${encodeURIComponent(g.id)}`}>Its request</Link>
                  <CopyButton small text={g.id} what="its id" label="Copy id" testid={`gen-copy-id-${g.id}`} />
                  {!isRunning(g.status) && !filesDeleted(g) && mayEither('generation:delete') && (
                    <>
                      <button type="button" className="btn btn-secondary btn-small" data-testid={`gen-revoke-links-${g.id}`} disabled={change.busy} onClick={() => void revokeLinks(g)}>Revoke links</button>
                      <button type="button" className="btn btn-danger btn-small" data-testid={`gen-delete-files-${g.id}`} disabled={change.busy} onClick={() => void deleteFiles(g)}>Delete files</button>
                    </>
                  )}
                </InFull>
              </div>
            )} />
          <Pager testid="gen-pagination" page={list.page} pages={made.data.total_pages} total={`${made.data.total.toLocaleString()} generations`} onPage={list.goTo} />
        </>
      )}
    </div>
  );
}

/** One generation, all of it: what its row in the list leaves out is read with it, and again whenever the row is another. `children` are its buttons. */
function InFull({ row, children }: { row: Generation; children: ReactNode }) {
  const whole = useLoad(row.left_out?.length ? JSON.stringify(row) : null, signal => client.generations.get(row.id, signal));
  const g = whole.data ?? row;
  const prompt = promptOf(g);
  return (
    <>
      <ErrorBanner error={whole.error} testid={`gen-whole-error-${row.id}`} onRetry={whole.reload} />
      {prompt && <p className="gen-prompt" data-testid={`gen-prompt-${row.id}`}>{prompt}</p>}
      <GenerationOutput generation={g} mediaTestId={`gen-media-${row.id}`} />
      <div className="mg-actions">{children}</div>
      <pre className="code-box">{JSON.stringify(g, null, 2)}</pre>
    </>
  );
}
