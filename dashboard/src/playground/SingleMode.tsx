import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { RotateCcw } from 'lucide-react';
import type { ParamSpec } from '@litegen/sdk';
import ErrorBanner from '../components/ErrorBanner';
import Field from '../components/Field';
import ModelUse from '../components/ModelUse';
import { opensOn } from '../components/model-list';
import { useTenant } from '../context/tenant';
import { calendarDay } from '../dates';
import { retryWaitMs } from '../errors';
import { useAction } from '../hooks/useAction';
import { useInAddress } from '../hooks/useInAddress';
import { newId } from '../ids';
import { formatCost } from '../money';
import { historyOwner, singleHistory, type PlaygroundHistoryEntry } from '../playground-history';
import { client } from '../sdk-client';
import ExtraParamsField from './ExtraParamsField';
import HistoryRows from './HistoryRows';
import ModelField from './ModelField';
import ParamField from './ParamField';
import RefImagesField from './RefImagesField';
import SingleResult, { type ResultTab, type Shown } from './SingleResult';
import {
  docsUrlOf, extraFromBody, fileNames, filesOnTheirWay, paramsFromBody, promptLength, promptMaxLength, promptUsage, refsFromBody, schemaInputs, sizeEnumOptions,
} from './params';
import { refsOfRoles, withoutInlineImage, withoutInlineMasks } from './ref-images';
import { CANCELLED, cancelledText, kindOfAnswer, runKindOf, runOne } from './run';
import { buildGenerationBody, buildSegmentationBody, effectiveSize, resendable, segmentImageRole, type FormState } from './single-request';
import type { ModeProps, Start } from './types';
import { useResultInView } from './useResultInView';
import { useServerChecks } from './useServerCheck';
import { useUnifiedParams } from './useUnifiedParams';

/** Params with a control of their own here, which the schema's panel leaves out. */
const DEDICATED = new Set(['seed', 'negative_prompt', 'size']);

const NO_SIZE = {
  model3d: 'Size doesn’t apply to 3D models: one job returns one mesh.',
  video: 'Size doesn’t apply to video models: they take a resolution or an aspect ratio.',
  segment: 'Size doesn’t apply to segmentation: the image comes back as masks.',
};

/** What the page keeps of the form; the model is in the address, and the prompt is both modes'. */
type Typed = Omit<FormState, 'model' | 'prompt'>;
const BLANK: Typed = { negativePrompt: '', seed: '', size: '', strict: true };

const text = (v: unknown) => (v == null ? '' : String(v));

/** A request's own fields, as the form holds them. */
const typedOf = (sent: Record<string, unknown>): Typed => (
  { negativePrompt: text(sent.negative_prompt), seed: text(sent.seed), size: text(sent.size), strict: sent.strict !== false });

/** What a request gave the model's own params, its pictures and the vendor's fields, as their controls hold them. */
const inputsOf = ({ body, files }: Start) => ({ params: paramsFromBody(body, files), refs: refsFromBody(body, files), extra: extraFromBody(body) });

/** A pause the server asked for (`Retry-After`): on until it is over. */
function usePause(): [on: boolean, pause: (ms: number) => void] {
  const [until, setUntil] = useState<number | null>(null);
  useEffect(() => {
    if (until === null) return;
    const timer = setTimeout(() => setUntil(null), until - Date.now());
    return () => clearTimeout(timer);
  }, [until]);
  return [until !== null, ms => setUntil(Date.now() + ms)];
}

/** One model, with everything it takes. */
export default function SingleMode({ models, prompt, onPrompt, start: from }: ModeProps & {
  /** The request to begin with, if there is one. Its prompt is the page's. */
  start?: Start;
}) {
  const { user, activeOrg } = useTenant();
  const owner = historyOwner(user?.id, activeOrg);
  const [form, setForm] = useState(() => (from ? typedOf(from.body) : BLANK));
  const [shown, setShown] = useState<Shown | null>(null);
  const [progress, setProgress] = useState<number | null>(null);
  const [tab, setTab] = useState<ResultTab>('image');
  const [history, setHistory] = useState(() => singleHistory.read(owner));
  const [paused, pause] = usePause();
  const run = useAction();
  const made = useResultInView(run.busy);

  // Leaving Single mode stops the waiting, not the job: it is found under Generations.
  const current = useRef<AbortController | null>(null);
  useEffect(() => () => current.current?.abort(), []);

  // In the address, so that a link can choose it, and a reload or Back finds it chosen.
  const { get, put } = useInAddress();
  const first = useMemo(() => opensOn(models), [models]);
  const model = get('model') || text(from?.body.model) || first;
  const selected = models.find(m => m.id === model);
  const kind = runKindOf(selected);
  const modelId = useId();

  // Params, reference images and provider passthrough come from the model's
  // schema, with Compare's machinery for the one model.
  const unified = useUnifiedParams(model ? [model] : [], DEDICATED, from && inputsOf(from));
  const schema = unified.schemasById[model];
  const declared = schema ? ((schema.params ?? {}) as Record<string, ParamSpec>) : undefined;
  const takes = (param: string) => declared === undefined || param in declared;
  const sizes = declared?.size ? sizeEnumOptions(declared.size) : [];
  const size = effectiveSize(form.size, sizes);
  const usage = schema ? promptUsage(schema) : 'required';
  const promptMax = promptMaxLength(schema);
  const docsUrl = docsUrlOf(schema);
  const roles = kind === 'segment' ? [segmentImageRole(model)] : unified.roles;

  // What would hold Generate back. The form's own gaps are the page's to say;
  // whether the model takes the request is the server's: the exact body goes
  // to the quote route, and a refusal is shown in its words.
  // Segmentation has no quote route; its submit says. Until the model's
  // schema is read there is nothing to ask about, nor to send: the pictures
  // and params picked would be left out.
  const segmentation = kind === 'segment' ? buildSegmentationBody(model, declared?.prompts, unified.form) : null;
  const quoted = kind !== 'segment' ? { kind, body: { ...buildGenerationBody({ ...form, model, prompt, size }, kind, usage, declared), ...schemaInputs(schema, unified.form) } } : null;
  const body = segmentation?.body ?? quoted!.body;
  const check = useServerChecks(schema && quoted ? [{ lane: 'single', ...quoted }] : [], run.busy).single ?? { problems: [], checking: false };
  const sending = filesOnTheirWay({ refs: refsOfRoles(unified.form.refs, roles), params: unified.form.params });
  const problems = [
    ...(segmentation?.problems.length ? [`This model ${segmentation.problems.join(', ')}.`] : []),
    ...sending.map(name => `${name} is still being sent.`),
    ...check.problems,
  ];

  const set = (patch: Partial<Typed>) => setForm(now => ({ ...now, ...patch }));

  /** A model switch starts its params afresh: values chosen for one model's
   *  schema mean nothing (or something else) on another's. Reference images
   *  stay — trying one input image on several models is the common case — and
   *  each model is only sent the roles it declares. */
  const choose = (id: string) => {
    put({ model: id });
    set({ size: '' });
    unified.setForm(now => ({ ...now, params: {}, extra: {} }));
  };

  const start = (id: string, about: string, request: Record<string, unknown>, files: Record<string, string>) => run.run(async () => {
    const what = runKindOf(models.find(m => m.id === id));
    const ctrl = new AbortController();
    current.current = ctrl;
    setShown({ kind: what, request, answer: null, dropped: [] });
    const began = performance.now();
    try {
      const answer = await runOne(client, what, request, {
        signal: ctrl.signal,
        onJob: dropped => setShown(now => now && { ...now, dropped }),
        onProgress: setProgress,
        // Unless a newer run is shown by then.
        onCancelled: said => setShown(now => (now?.request === request ? { ...now, cancelled: said } : now)),
      });
      const tookMs = Math.round(performance.now() - began);
      setShown(now => now && { ...now, answer, tookMs });
      setTab('image');
      const requestBody = withoutInlineImage(request);
      singleHistory.push(owner, {
        id: newId(), model: id, prompt: about, timestamp: new Date().toISOString(), requestBody, responseBody: withoutInlineMasks(answer), tookMs, files,
        ...(requestBody === request ? {} : { strippedRefs: 1 }),
      });
      setHistory(singleHistory.read(owner));
    } catch (e) {
      if (ctrl.signal.aborted) return setShown(now => now && { ...now, cancelled: now.cancelled ?? cancelledText(what) });
      const wait = retryWaitMs(e);
      if (wait !== undefined) pause(wait);
      throw e;
    } finally {
      setProgress(null);
    }
  });

  const open = ({ model: id, prompt: about, requestBody: sent, responseBody, tookMs, files }: PlaygroundHistoryEntry) => {
    run.setError('');
    // What its model takes may not have been read before: ask again, and say so again.
    if (unified.unread.length > 0) unified.retry();
    put({ model: id });
    onPrompt(about);
    setForm(typedOf(sent));
    unified.setForm(now => ({ ...now, ...inputsOf({ body: sent, files }) }));
    setShown({ kind: kindOfAnswer(responseBody), request: sent, answer: responseBody, tookMs, dropped: [] });
    setTab('image');
  };

  const again = (entry: PlaygroundHistoryEntry) => {
    open(entry);
    const n = entry.strippedRefs;
    if (n) {
      // Sent as kept, it would run without the image: where that is optional, a different, billed job.
      run.setError(`This run used ${n === 1 ? 'an image' : `${n} images`} that history does not keep. Add ${n === 1 ? 'it' : 'them'} again, then Generate.`);
      return;
    }
    void start(entry.model, entry.prompt, resendable(runKindOf(models.find(m => m.id === entry.model)), entry.requestBody), entry.files ?? {});
  };

  return (
    <>
      <ErrorBanner intoView error={unified.unreadWhy && `What ${model} takes could not be read, so nothing can be made with it yet. ${unified.unreadWhy}`} testid="playground-schema-error" onRetry={unified.retry} />

      <div className="playground-layout">
        <div className="card form-stack">
          <div className="field">
            <label className="field-label" htmlFor={modelId}>Model</label>
            <ModelField id={modelId} models={models} value={model} disabled={run.busy} onChange={choose} />
          </div>
          {selected && <ModelUse model={selected} testid="playground-model-needs" />}
          {model && !selected && models.length > 0 && <p className="note-warn" data-testid="playground-model-gone">{model} is not offered here.</p>}
          {selected?.retires_at && (
            <p className="note-warn" data-testid="playground-model-ends">
              It ends on {calendarDay(selected.retires_at)}.
              {selected.replaced_by && <> Its provider names <button type="button" className="link-button" onClick={() => choose(selected.replaced_by!)}>{selected.replaced_by}</button> in its place.</>}
            </p>
          )}
          {(selected?.description || docsUrl) && (
            <p className="muted small">
              {selected?.description && <span data-testid="playground-model-description">{selected.description}</span>}{' '}
              {docsUrl && <a href={docsUrl} target="_blank" rel="noreferrer" data-testid="playground-model-docs">Provider API reference ↗</a>}
            </p>
          )}

          {usage === 'unused' ? (
            <p className="muted small" data-testid="playground-prompt-unused">This model takes no prompt: it works from the input image.</p>
          ) : (
            <Field label={usage === 'optional' ? 'Prompt (optional)' : 'Prompt'}>
              <textarea className="input" data-testid="playground-prompt" rows={3} value={prompt} onChange={e => onPrompt(e.target.value)}
                placeholder={kind === 'model3d' ? 'Describe the 3D model…' : kind === 'video' ? 'Describe the clip…' : 'Describe the image…'} />
              {promptMax != null && <span data-testid="playground-prompt-count">{promptLength(prompt).toLocaleString()} / {promptMax.toLocaleString()} characters</span>}
            </Field>
          )}

          <RefImagesField roles={roles} refs={unified.form.refs} maxTotal={kind === 'segment' ? 1 : unified.maxRefs} totalSelected={1} disabled={run.busy}
            maxRequestBytes={selected?.capabilities.max_request_bytes}
            onChange={change => unified.setForm(now => ({ ...now, refs: change(now.refs) }))} />

          <Field label={takes('negative_prompt') ? 'Negative prompt (optional)' : 'Negative prompt (this model takes none)'}>
            <textarea className="input" data-testid="playground-negative-prompt" rows={2} disabled={!takes('negative_prompt')} placeholder="What to exclude…"
              value={form.negativePrompt} onChange={e => set({ negativePrompt: e.target.value })} />
          </Field>
          <div className="playground-form-row">
            <Field label={takes('seed') ? 'Seed' : 'Seed (this model takes none)'}>
              <input type="number" className="input" data-testid="playground-seed" disabled={!takes('seed')} placeholder="Random" value={form.seed} onChange={e => set({ seed: e.target.value })} />
            </Field>
            <Field label="Size">
              {sizes.length > 0 ? (
                <select className="input" data-testid="playground-size" value={size} disabled={kind !== 'image'} onChange={e => set({ size: e.target.value })}>
                  {sizes.map(s => <option key={s} value={s}>{s}</option>)}
                </select>
              ) : (
                <input type="text" className="input" data-testid="playground-size" value={size} disabled={kind !== 'image'} placeholder="e.g. 1024x1024" onChange={e => set({ size: e.target.value })} />
              )}
            </Field>
          </div>
          {kind !== 'image' && <p className="muted small" data-testid="playground-3d-param-note">{NO_SIZE[kind]}</p>}

          {unified.merged.length > 0 && (
            <div className="form-stack" data-testid="playground-params">
              {unified.merged.map(p => (
                // Keyed by model too: a model switch starts every control
                // afresh, a source picker's list of generations included.
                <ParamField key={`${model}:${p.name}`} name={p.name} spec={p.spec} models={p.models} totalSelected={1} value={unified.params[p.name]}
                  onChange={v => unified.setParam(p.name, v)} onReset={p.name in unified.form.params ? () => unified.resetParam(p.name) : undefined} />
              ))}
            </div>
          )}
          <ExtraParamsField extras={unified.extras} values={unified.form.extra} totalSelected={1} docsUrl={docsUrl} disabled={run.busy}
            onChange={(key, raw) => unified.setForm(now => ({ ...now, extra: { ...now.extra, [key]: raw } }))} />

          <label className="toggle-row">
            <input type="checkbox" data-testid="playground-strict" checked={form.strict} onChange={e => set({ strict: e.target.checked })} />
            Strict mode: refuse what the model can’t take, instead of dropping it
          </label>
          {'costUsd' in check && check.costUsd != null && <div data-testid="playground-cost">Estimated cost: <strong>{formatCost(check.costUsd)}</strong></div>}
          <button type="button" className="btn btn-primary btn-wide" data-testid="playground-generate" disabled={!schema || run.busy || paused || problems.length > 0}
            // The server has not judged this body yet: nothing holds it back meanwhile.
            data-checking={check.checking || undefined} onClick={() => void start(model, prompt, body, fileNames(unified.form))}>
            {!run.busy ? 'Generate' : progress != null ? `Generating… ${progress}%` : 'Generating…'}
          </button>
          {run.busy && <button type="button" className="btn btn-danger btn-wide" data-testid="playground-cancel" onClick={() => current.current?.abort(CANCELLED)}>Cancel</button>}
          {problems.length > 0 && !run.busy && (
            <div className={prompt.trim() ? 'note-warn' : 'hint'} data-testid="playground-problems">{problems.map((p, i) => <div key={i}>{p}</div>)}</div>
          )}
        </div>

        <div ref={made} className="card">
          {/* Not over the form: it goes as the next run begins, and would take the button with it. */}
          <ErrorBanner error={run.error} testid="playground-error" />
          <SingleResult shown={shown} kind={kind} busy={run.busy} progress={progress} tab={tab} onTab={setTab} />
        </div>
      </div>

      <HistoryRows title="History" tid="playground-history" entries={history} busy={run.busy} about={e => e.model} onOpen={open}
        onDelete={e => { singleHistory.remove(owner, e.id); setHistory(singleHistory.read(owner)); }}
        more={(entry, i) => (
          <button type="button" className="btn btn-small" data-testid={`playground-history-resubmit-${i}`} aria-label="Run again" title="Run again"
            disabled={run.busy || paused} onClick={e => { e.stopPropagation(); again(entry); }}>
            <RotateCcw size={12} aria-hidden="true" />
          </button>
        )} />
    </>
  );
}
