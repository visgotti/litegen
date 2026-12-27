import { useState } from 'react';
import type { ModelInfo } from '@litegen/sdk';
import ErrorBanner from '../components/ErrorBanner';
import Field from '../components/Field';
import ModelUse from '../components/ModelUse';
import Tabs from '../components/Tabs';
import { useConfirm } from '../components/confirm';
import { byProvider } from '../components/model-list';
import { useTenant } from '../context/tenant';
import { newId } from '../ids';
import { formatCost, formatTotal } from '../money';
import { compareHistory, historyOwner } from '../playground-history';
import { client } from '../sdk-client';
import ExtraParamsField from './ExtraParamsField';
import HistoryRows from './HistoryRows';
import ModelPicker from './ModelPicker';
import ParamField from './ParamField';
import RefImagesField from './RefImagesField';
import ResultGrid from './ResultGrid';
import { MAX_IMAGES, fanOutJobs, fileNames, filesOnTheirWay, promptUsage, seedMaxOf } from './params';
import { refsOfRoles } from './ref-images';
import { runKindOf } from './run';
import { checkWithServer } from './server-check';
import type { CompareJob, MediaKind, ModeProps, Start } from './types';
import { useFanOut } from './useFanOut';
import { useServerChecks } from './useServerCheck';
import { useUnifiedParams } from './useUnifiedParams';

const VIEWS = [{ value: 'results', label: 'Results' }, { value: 'requests', label: 'Requests' }] as const;

/** A run that costs more than this asks first: a few clips can cost what a month of pictures does. */
const ASK_FROM_USD = 5;
/** How long a press of Generate waits for a quote. */
const QUOTE_MS = 5000;

const MAKES: Record<MediaKind, string> = { image: 'image', video: 'clip', model3d: '3D model' };
const DESCRIBE: Record<MediaKind, string> = { image: 'Describe the image…', video: 'Describe the clip…', model3d: 'Describe the 3D model…' };

/** `2 images, 1 clip and 1 3D model`. */
function countOf(jobs: ReadonlyArray<{ mediaType: MediaKind }>): string {
  const parts = (Object.keys(MAKES) as MediaKind[]).flatMap(kind => {
    const n = jobs.filter(j => j.mediaType === kind).length;
    return n === 0 ? [] : [`${n} ${MAKES[kind]}${n === 1 ? '' : 's'}`];
  });
  return parts.length < 2 ? parts.join('') : `${parts.slice(0, -1).join(', ')} and ${parts.at(-1)}`;
}

const short = (ids: string[]) => ids.map(id => id.split('/').pop()).join(', ');

/** One prompt over several models, side by side. */
export default function CompareMode({ models, prompt, onPrompt, onGoOn }: ModeProps & {
  /** Take one of the requests to Single mode. */
  onGoOn: (start: Start) => void;
}) {
  const { user, activeOrg } = useTenant();
  const owner = historyOwner(user?.id, activeOrg);
  // Masks are not something to compare by a prompt: their models have an endpoint, and an image of their own.
  const usable = models.filter(m => runKindOf(m) !== 'segment');
  const [selected, setSelected] = useState<string[]>([]);
  const [view, setView] = useState<'results' | 'requests'>('results');
  const [history, setHistory] = useState(() => compareHistory.read(owner));
  const { merged, roles, maxRefs, extras, form, params, setForm, setParam, resetParam, buildRequests, schemasById, unread, unreadWhy, retry } = useUnifiedParams(selected);
  const { tiles, running, run, cancel } = useFanOut();
  const ask = useConfirm();
  const [asking, setAsking] = useState(false);

  const chosen = usable.filter(m => selected.includes(m.id));
  const mediaTypeOf = (id: string): MediaKind => usable.find(m => m.id === id)?.media_type ?? 'image';
  const kinds = new Set(chosen.map(m => m.media_type));
  // What can't run is said by provider: what one of its models lacks they all do.
  const lacking = byProvider(chosen.filter(m => !m.is_available));
  // Models that take no prompt never receive the shared one (see
  // promptForModel); the box only disappears when no selected model takes it.
  const noPrompt = selected.filter(id => schemasById[id] && promptUsage(schemasById[id]) === 'unused');

  const requests = buildRequests(selected, prompt);
  const jobs = fanOutJobs(requests.map(r => ({ ...r, mediaType: mediaTypeOf(r.modelId), seedMax: seedMaxOf(schemasById[r.modelId]) })), Number(form.n));

  // Each model's request goes to its quote route: a model the server
  // would refuse blocks the run, in the server's words, instead of failing its
  // tile; the quotes are also the cost preview. Not while a run is going.
  const checks = useServerChecks(running ? [] : requests.map(r => ({ lane: r.modelId, kind: mediaTypeOf(r.modelId), body: r.request })));
  const blocked = requests.map(r => ({ id: r.modelId, problems: checks[r.modelId]?.problems ?? [] })).filter(b => b.problems.length > 0);
  const checking = requests.some(r => checks[r.modelId]?.checking);
  // A model the server quoted nothing for (no key for its provider) counts nothing.
  const cost = !running && jobs.length > 0 && !checking && blocked.length === 0 ? jobs.reduce((sum, j) => sum + (checks[j.modelId]?.costUsd ?? 0), 0) : null;
  const sending = filesOnTheirWay({ refs: refsOfRoles(form.refs, roles), params: form.params });
  // Picked a moment ago: what it takes is still being read, and it would be left out.
  const reading = selected.some(id => !schemasById[id] && !unread.includes(id));

  const toggle = (id: string) => setSelected(now => (now.includes(id) ? now.filter(x => x !== id) : [...now, id]));
  /** Every model of a group, or none of them when all were selected. */
  const toggleGroup = (ids: string[]) => setSelected(now => (ids.every(id => now.includes(id)) ? now.filter(id => !ids.includes(id)) : [...new Set([...now, ...ids])]));

  /** What one of a model's jobs costs, for the question before a dear run: its quote, asked for now if it is still on its way, else its list price. */
  const priceOfOne = async ({ id, is_available, media_type, pricing }: ModelInfo): Promise<number> => {
    if (!is_available) return 0; // it reaches no provider
    const check = checks[id];
    const request = requests.find(r => r.modelId === id)?.request;
    const quote = check?.checking && request ? await checkWithServer(media_type, request, client, AbortSignal.timeout(QUOTE_MS)) : check;
    return quote?.costUsd ?? pricing?.base_cost_usd ?? 0;
  };
  const priceOfRun = async (picked: CompareJob[]): Promise<number> => {
    const each = new Map(await Promise.all(chosen.map(async m => [m.id, await priceOfOne(m)] as const)));
    return picked.reduce((sum, j) => sum + (each.get(j.modelId) ?? 0), 0);
  };

  const generate = async (only?: string) => {
    const picked = only ? jobs.filter(j => j.modelId === only) : jobs;
    if (asking || picked.length === 0 || picked.some(j => blocked.some(b => b.id === j.modelId))) return;
    setAsking(true);
    const usd = await priceOfRun(picked);
    const agreed = usd <= ASK_FROM_USD || await ask({
      title: `Make ${countOf(picked)} for about ${formatTotal(usd)}?`,
      body: 'Each is billed once it is made, whether you keep it or not.',
      action: 'Generate',
    });
    setAsking(false);
    if (!agreed) return;
    setView('results');
    // Written as the run starts, since it holds only what was asked. At its
    // end the person may have signed out, and their history been forgotten.
    const made = requests.filter(r => picked.some(j => j.modelId === r.modelId));
    compareHistory.push(owner, {
      id: newId(), kind: 'multi', prompt, timestamp: new Date().toISOString(),
      models: made.map(r => r.modelId),
      results: made.map(r => ({ model: r.modelId, request: r.request as unknown as Record<string, unknown> })),
    });
    setHistory(compareHistory.read(owner));
    await run(picked, only);
  };

  return (
    <>
      <div className="playground-layout">
        <div className="card form-stack">
          <ModelPicker models={usable} selected={selected} onToggle={toggle} onToggleGroup={toggleGroup} />
          {usable.length < models.length && <p className="pg-param-description">A model that cuts an image into masks runs in Single mode.</p>}
          {lacking.map(({ provider, models: of }) => (
            <ModelUse key={provider} model={of[0]} testid={`pg-needs-${provider}`} named={of.length > 3 ? `${of[0].id} and ${of.length - 1} more` : of.map(m => m.id).join(', ')} />
          ))}
          <ErrorBanner intoView error={unreadWhy && `Left out, since what ${unread.length === 1 ? 'it takes' : 'they take'} could not be read: ${unread.join(', ')}. ${unreadWhy}`}
            testid="pg-schemas-error" onRetry={retry} />

          {selected.length > 0 && noPrompt.length === selected.length ? (
            <p className="pg-param-description" data-testid="pg-prompt-unused">
              {selected.length === 1 ? 'This model takes' : 'These models take'} no prompt — they generate from the input image.
            </p>
          ) : (
            <div>
              <Field label="Prompt">
                <textarea className="input" data-testid="pg-prompt" rows={3} value={prompt} onChange={e => onPrompt(e.target.value)}
                  placeholder={kinds.size === 1 ? DESCRIBE[[...kinds][0]] : 'Describe what to make…'} />
              </Field>
              {noPrompt.length > 0 && (
                <span className="pg-param-description" data-testid="pg-prompt-not-sent">Not sent to {short(noPrompt)} — {noPrompt.length === 1 ? 'it takes' : 'they take'} no prompt.</span>
              )}
            </div>
          )}

          <RefImagesField roles={roles} refs={form.refs} maxTotal={maxRefs} totalSelected={selected.length} disabled={running}
            onChange={change => setForm(now => ({ ...now, refs: change(now.refs) }))} />
          {merged.length > 0 && (
            <div className="pg-params" data-testid="pg-params">
              {merged.map(p => (
                <ParamField key={p.name} name={p.name} spec={p.spec} models={p.models} apart={p.apart} mixed={p.mixed} totalSelected={selected.length} value={params[p.name]}
                  onChange={v => setParam(p.name, v)} onReset={p.name in form.params ? () => resetParam(p.name) : undefined} />
              ))}
            </div>
          )}
          <ExtraParamsField extras={extras} values={form.extra} totalSelected={selected.length} disabled={running}
            onChange={(key, raw) => setForm(now => ({ ...now, extra: { ...now.extra, [key]: raw } }))} />

          <div className="playground-form-row">
            <Field label="Seed">
              <input type="number" className="input" data-testid="pg-seed" placeholder="Random" value={form.seed} onChange={e => setForm(now => ({ ...now, seed: e.target.value }))} />
            </Field>
            <Field label={`Images of each model (1–${MAX_IMAGES})`}>
              <input type="number" className="input" data-testid="pg-n" min={1} max={MAX_IMAGES} value={form.n} disabled={kinds.size > 0 && !kinds.has('image')}
                onChange={e => setForm(now => ({ ...now, n: e.target.value }))} />
            </Field>
          </div>
          {kinds.has('image') && kinds.size > 1 && <p className="pg-param-description" data-testid="pg-n-note">Of a model that makes clips or 3D models one is made, whatever the number of images.</p>}
          <label className="toggle-row">
            <input type="checkbox" data-testid="pg-strict" checked={form.strict} onChange={e => setForm(now => ({ ...now, strict: e.target.checked }))} />
            Strict mode: refuse what a model can&apos;t take, instead of dropping it
          </label>

          {cost != null && <div className="pg-cost" data-testid="pg-cost">Est. cost: {formatCost(cost)}</div>}
          {blocked.length > 0 && (
            <ul className="pg-problems" data-testid="pg-problems">
              {blocked.map(b => <li key={b.id} data-testid={`pg-problems-${b.id}`}><code>{b.id}</code> {b.problems.join(' ')}</li>)}
            </ul>
          )}
          {sending.map((name, i) => <p key={i} className="pg-problems-inline">{name} is still being sent.</p>)}
          {running ? (
            <button type="button" className="btn btn-danger" data-testid="pg-cancel" onClick={cancel}>Cancel</button>
          ) : (
            <button type="button" className="btn btn-primary" data-testid="pg-generate" disabled={jobs.length === 0 || reading || asking || blocked.length > 0 || sending.length > 0}
              data-checking={checking || undefined} onClick={() => void generate()}>
              Generate {countOf(jobs)}
            </button>
          )}
        </div>

        <div className="card">
          <Tabs label="Results or requests" testid="pg-view" tabs={VIEWS} value={view} onChange={setView} />
          {view === 'results'
            ? (
              <ResultGrid tiles={tiles} onRerun={id => void generate(id)} rerunDisabled={running}
                onGoOn={tile => onGoOn({ body: tile.request as unknown as Record<string, unknown>, files: fileNames({ refs: form.refs, params: form.params }) })} />
            )
            : <pre className="code-box" data-testid="pg-requests-json">{JSON.stringify(requests, null, 2)}</pre>}
        </div>
      </div>

      <HistoryRows title="Recent compare runs" tid="pg-history" entries={history} busy={running} about={e => `${e.models.length} models`}
        onOpen={e => { setSelected(e.models); onPrompt(e.prompt); }}
        onDelete={e => { compareHistory.remove(owner, e.id); setHistory(compareHistory.read(owner)); }} />
    </>
  );
}
