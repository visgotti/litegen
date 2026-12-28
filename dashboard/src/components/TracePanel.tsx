import { useMemo, useState, type ReactNode } from 'react';
import { Link } from 'react-router-dom';
import type { RequestArtifact } from '@litegen/sdk';
import { useTenant } from '../context/tenant';
import { tookText } from '../dates';
import { statusOf } from '../errors';
import { isFileRoute } from '../file-route';
import { useFileSource } from '../file-src';
import { useAction } from '../hooks/useAction';
import { useLoad } from '../hooks/useLoad';
import { formatCost } from '../money';
import { queryOf, type Asked } from '../query';
import { appOf, readRequest, type RequestRow } from '../reads';
import { client, clientHere } from '../sdk-client';
import CopyButton from './CopyButton';
import ErrorBanner from './ErrorBanner';
import GenerationOutput from './GenerationOutput';
import NotShown from './NotShown';
import Part from './Part';
import ResultLinks from './ResultLinks';
import SidePanel from './SidePanel';
import StoredLinks from './StoredLinks';
import Tabs from './Tabs';
import When from './When';
import { useConfirm } from './confirm';
import { POLL_INTERVAL_MS, artifactNote, checkAllDeleted, deleteTarget, isRunning, resolvesViaGeneration } from './generation-output';
import { orNull } from './limits';
import { actsIn, listsModels } from './permissions';
import { mediaName, shortId } from './requests';
import { fileNameOf } from './result-file';
import { useCan } from './useCan';

const TAB_KEY = 'litegen_trace_panel_tab';
const TABS = [
  { value: 'visual', label: 'Visual' },
  { value: 'prompt', label: 'Prompt' },
  { value: 'params', label: 'Params' },
  { value: 'response', label: 'JSON' },
] as const;
type Tab = (typeof TABS)[number]['value'];

/**
 * One request in full: whose it was and what became of it, then its result, its prompt, its parameters and its row in
 * the log. The list it was opened from may hand that row over (`row`). Key it by `id`: another request is another panel.
 */
export default function TracePanel({ id, row: listed, allApps = false, onClose }: {
  id: string;
  row?: RequestRow;
  /** That list has the requests of all the organization's applications. */
  allApps?: boolean;
  onClose: () => void;
}) {
  const can = useCan();
  const { who, activeApp } = useTenant();
  // Whoever runs a hosted gateway reads whose a request was and what became of it, in every organization, and nothing of what was asked for.
  const outside = who?.kind === 'key' && !who.org;
  const [tab, setTab] = useState<Tab>(() => TABS.find(t => t.value === localStorage.getItem(TAB_KEY))?.value ?? 'visual');
  const cut = listed && 'left_out' in listed && !!listed.left_out?.length;
  const row = useLoad(listed && (!cut || outside) ? null : 'log', signal => readRequest(id, outside, signal));
  const entry = cut ? row.data ?? listed : listed ?? row.data;
  const app = appOf(entry);
  const elsewhere = !outside && app !== null && app !== actsIn(who, activeApp);
  // What a person made in another application is read, and deleted, in that one: a key has but its own.
  const there = useMemo(() => (elsewhere && who?.kind === 'person' ? clientHere({ activeAppId: app }) : client), [elsewhere, who, app]);
  // What was asked for and what came of it: null where nothing is kept of it, `theirs` where it is not this reader's to see.
  const artifact = useLoad(outside ? null : 'artifact', async signal => {
    try {
      return await orNull(there.logs.getArtifact(id, signal));
    } catch (e) {
      if (statusOf(e) === 403) return 'theirs' as const;
      throw e;
    }
  });
  const kept = artifact.data === 'theirs' ? undefined : artifact.data;
  const change = useAction();
  const confirm = useConfirm();

  const pick = (t: Tab) => {
    setTab(t);
    localStorage.setItem(TAB_KEY, t);
  };

  const deleteFiles = async () => {
    const target = deleteTarget(id, kept ?? null);
    if (!(await confirm({ title: 'Delete files and prompt?', body: target.confirm, action: 'Delete files' }))) return;
    void change.run(async () => {
      const answer = await there.generations.delete(target.generationId);
      artifact.reload();
      checkAllDeleted(answer);
    }, { done: 'Files and request deleted' });
  };

  const mayDelete = can('generation:delete:any') || can('generation:delete:own');
  // A failed request made no files, and deleted ones are gone.
  const deletable = mayDelete && kept && !['deleted', 'error'].includes(kept.output_kind);
  const closed = outside || artifact.data === 'theirs';
  return (
    <SidePanel
      title={<>Request <code>{id}</code></>}
      testid="trace-panel"
      closeTestid="trace-panel-close"
      onClose={onClose}
      actions={(
        <>
          <CopyButton small text={id} what="the request’s id" label="Copy id" testid="trace-copy-id" />
          {kept?.prompt && can('generation:create') && <Link className="btn btn-small" data-testid="trace-playground" to={`/playground?request=${encodeURIComponent(id)}`}>Playground</Link>}
          {deletable && <button type="button" className="btn btn-danger btn-small" data-testid="trace-delete-files" disabled={change.busy} onClick={() => void deleteFiles()}>Delete files</button>}
        </>
      )}
    >
      <div className="side-panel-content side-panel-summary">
        <ErrorBanner error={row.error} testid="trace-log-error" onRetry={row.reload} />
        {row.loading && !entry && <div className="muted">Loading…</div>}
        {entry && <Summary entry={entry} outside={outside} elsewhere={elsewhere} wide={!outside && (allApps || elsewhere)} />}
      </div>
      {!closed && <Tabs label="About this request" testid="trace-tab" tabs={TABS} value={tab} onChange={pick} />}
      <div className="side-panel-content">
        <ErrorBanner error={change.error} testid="trace-delete-error" />
        <ErrorBanner error={artifact.error} testid="trace-error" onRetry={artifact.reload} />
        {artifact.loading && <div className="muted">Loading…</div>}
        {closed && (
          <p className="hint" data-testid="trace-closed">
            {outside ? 'What was asked for, and what came of it, is for the organization alone.' : 'What was asked for, and what came of it, is for whoever made the request, and an owner or admin.'}
          </p>
        )}
        {!closed && tab === 'visual' && kept !== undefined && <Visual artifact={kept} model={entry?.model} />}
        {!closed && tab === 'prompt' && kept !== undefined && <Prompt artifact={kept} />}
        {!closed && tab === 'params' && kept !== undefined && <Params artifact={kept} />}
        {(closed || tab === 'response') && entry && (
          <Part title="Its row in the log"><pre className="code-box" data-testid="trace-response-json">{JSON.stringify(entry, null, 2)}</pre></Part>
        )}
      </div>
    </SidePanel>
  );
}

/** Whose request it was and what became of it, with the way to what else they asked for and spent. */
function Summary({ entry: r, outside, elsewhere, wide }: {
  entry: RequestRow;
  /** For whoever has no page of an organization's own. */
  outside: boolean;
  /** It was made in another application than one acts in, whose keys and log have no page here. */
  elsewhere: boolean;
  /** What else they asked for is all of the organization's, which Spend lists and no log does. */
  wide: boolean;
}) {
  const can = useCan();
  const { who } = useTenant();
  const org_id = outside && 'org_id' in r ? r.org_id ?? undefined : undefined;
  const theirs = (whose: 'org' | 'key' | 'person' | 'end-user', asked: Asked) => (
    <span className="small muted">
      {!wide && <><Link data-testid={`trace-${whose}-requests`} to={`/logs?${queryOf({ org_id, ...asked })}`}>requests</Link>{' · '}</>}
      <Link data-testid={`trace-${whose}-spend`} to={`/spend?${queryOf({ org_id, ...asked })}`}>{wide ? 'requests and spend' : 'spend'}</Link>
    </span>
  );
  const keyName = r.key_id && (r.key_name ?? `key ${shortId(r.key_id)}`);
  const mayKeys = !elsewhere && (can('key:read:any') || can('key:read:own'));
  return (
    <dl className="facts" data-testid="trace-summary">
      <Fact name="Status">
        <span className={`badge ${r.status}`}>{r.status}</span> {r.cache_hit && <span className="badge">cache hit</span>}
      </Fact>
      {r.error && <Fact name="Why it failed"><div className="said-no why">{r.error}</div></Fact>}
      {org_id && 'org_name' in r && <Fact name="Organization">{r.org_name ?? shortId(org_id)} {theirs('org', {})}</Fact>}
      {'app_name' in r && r.app_name && <Fact name="Application">{r.app_name}</Fact>}
      <Fact name="Made by">
        {r.key_id && <>{mayKeys ? <Link to={`/keys?key=${r.key_id}`}>{keyName}</Link> : keyName}{r.user_email && `, a key of ${r.user_email}`} {theirs('key', { key_id: r.key_id })}</>}
        {!r.key_id && r.user_id && <>{r.user_email ?? `person ${shortId(r.user_id)}`} {theirs('person', { user_id: r.user_id })}</>}
        {!r.key_id && !r.user_id && 'the master key'}
      </Fact>
      {r.end_user && (
        <Fact name="End user">
          {outside ? r.end_user : <Link to={`/end-users?${queryOf({ id: r.end_user })}`}>{r.end_user}</Link>} {theirs('end-user', { end_user: r.end_user })}
        </Fact>
      )}
      {!!r.tags?.length && <Fact name="Tags">{r.tags.join(', ')}</Fact>}
      <Fact name="Model">{listsModels(who) ? <Link to={`/models?${queryOf({ model: r.model })}`}>{r.model}</Link> : r.model} <span className="small muted">{mediaName(r.media_type)} · {r.provider}</span></Fact>
      <Fact name="Time"><When at={r.created_at} /></Fact>
      <Fact name="Took">{tookText(r.latency_ms)}</Fact>
      <Fact name="Cost">{formatCost(r.cost_usd)}</Fact>
    </dl>
  );
}

const NOTHING_KEPT = <div className="muted">Nothing is kept of what this request asked for and got.</div>;

function Visual({ artifact, model = '' }: { artifact: RequestArtifact | null; model?: string }) {
  const can = useCan();
  // A key that only manages reads the log, and no generation: neither a clip or a mesh, which only that has, nor a private application's file.
  const reads = can('generation:read:own') || can('generation:read:any');
  const [kind, value] = [artifact?.output_kind, artifact?.output_value];
  const elsewhere = !reads && artifact !== null && (resolvesViaGeneration(artifact) || (kind === 'url' && !!value && isFileRoute(value)));
  // A private app's file route is fetched with the dashboard's credentials.
  const { src: urlSrc, refused } = useFileSource(kind === 'url' && !elsewhere ? value : undefined);
  if (!artifact) return NOTHING_KEPT;
  if (elsewhere) {
    return (
      <div data-testid="trace-visual-elsewhere" className="muted">
        The log has what was asked for: it is under Prompt and Params. What came of it is with its generation, which takes a key with the <code>generate</code> or <code>read</code> scope.
      </div>
    );
  }
  // The generation's own file, since an older log's copy may be cut; the log's address for whoever reads no generation.
  const links = reads ? <StoredLinks id={artifact.request_id} testid="trace-visual" />
    : kind === 'url' && <ResultLinks file={{ url: value, name: fileNameOf({ model, id: artifact.request_id, url: value }) }} testid="trace-visual" />;
  if (artifact.output_kind === 'error') {
    return <div data-testid="trace-visual-error" className="muted">It failed, so there is nothing to see.</div>;
  }
  if (artifact.output_kind === 'not_kept') {
    return (
      <div data-testid="trace-visual-not-kept" className="muted">
        Not kept: this request kept nothing (<code>keep_outputs: false</code>), so LiteGen has no copy of its output.
      </div>
    );
  }
  // A cache hit (its answer is an earlier generation's) or an output whose
  // files were deleted: the log keeps no copy of either.
  const note = artifactNote(artifact);
  if (note) return <div data-testid={note.testId} className="muted">{note.text}</div>;
  if (artifact.output_kind === 'b64' && artifact.output_value) {
    return (
      <>
        {artifact.output_truncated && <p className="note-warn">Preview only: the full output is over the 2 MB a log keeps.</p>}
        <img className="media" data-testid="trace-visual-image" src={`data:${artifact.output_mime || 'image/png'};base64,${artifact.output_value}`} alt="Generated output" />
        {links}
      </>
    );
  }
  if (resolvesViaGeneration(artifact)) return <FromGeneration id={artifact.request_id} />;
  if (artifact.output_kind === 'url' && artifact.output_value) {
    if (refused) return <NotShown why={refused} />;
    // A GIF clip is served as image/gif, which an <img> animates.
    const isVideo = artifact.media_type === 'video' && !artifact.output_mime?.startsWith('image/');
    return (
      <>
        {isVideo
          ? <video className="media" data-testid="trace-visual-video" controls src={urlSrc} />
          : <img className="media" data-testid="trace-visual-image" src={urlSrc} alt="Generated output" />}
        {links}
      </>
    );
  }
  return <div className="muted">No output available.</div>;
}

/** The result of a job, which its generation's row has, not the artifact; asked for again while it runs. */
function FromGeneration({ id }: { id: string }) {
  const generation = useLoad('generation', signal => client.generations.get(id, signal), g => (g && isRunning(g.status) ? POLL_INTERVAL_MS : undefined));
  return (
    <>
      <ErrorBanner error={generation.error} testid="trace-generation-error" onRetry={generation.reload} />
      {generation.loading && <div className="muted">Loading the result…</div>}
      {generation.data && <GenerationOutput generation={generation.data} />}
    </>
  );
}

interface RefMeta { role?: string; kind?: string; source_summary?: string }

/** The reference images a request named, as the log kept them. */
function refsOf(kept: unknown): RefMeta[] {
  if (Array.isArray(kept)) return kept as RefMeta[];
  if (typeof kept !== 'string') return [];
  try {
    const parsed: unknown = JSON.parse(kept);
    return Array.isArray(parsed) ? (parsed as RefMeta[]) : [];
  } catch {
    return [];
  }
}

function Prompt({ artifact }: { artifact: RequestArtifact | null }) {
  if (!artifact) return NOTHING_KEPT;
  const refs = refsOf(artifact.refs_meta_json);
  return (
    <>
      <Part title="Prompt">
        <div className="code-box prose" data-testid="trace-prompt-text">{artifact.prompt || <span className="muted">No prompt recorded</span>}</div>
      </Part>
      {artifact.negative_prompt && (
        <Part title="Negative prompt"><div className="code-box prose" data-testid="trace-prompt-negative">{artifact.negative_prompt}</div></Part>
      )}
      {refs.length > 0 && (
        <Part title={`Reference images (${refs.length})`}>
          {refs.map((ref, i) => (
            <div key={i} className="code-box prose" data-testid={`trace-prompt-ref-${i}`}>
              role: {ref.role || 'none'} · kind: {ref.kind}
              <div className="muted small">{ref.source_summary}</div>
            </div>
          ))}
        </Part>
      )}
    </>
  );
}

function Params({ artifact }: { artifact: RequestArtifact | null }) {
  const kept = artifact?.params_json;
  const params = Object.entries(kept && typeof kept === 'object' && !Array.isArray(kept) ? (kept as Record<string, unknown>) : {}).filter(([, v]) => v != null);
  return (
    <Part title="Generation params">
      <dl className="facts" data-testid="trace-params-table">
        {params.length === 0 && <dt>No params recorded</dt>}
        {params.map(([k, v]) => <Fact key={k} name={k}>{typeof v === 'object' ? JSON.stringify(v) : String(v)}</Fact>)}
      </dl>
    </Part>
  );
}

function Fact({ name, children }: { name: string; children: ReactNode }) {
  return <><dt>{name}</dt><dd>{children}</dd></>;
}
