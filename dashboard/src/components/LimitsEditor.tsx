import { useState, type ReactNode } from 'react';
import type { EntityLimits, LimitsInput, ModelInfo } from '@litegen/sdk';
import { useAction } from '../hooks/useAction';
import { useFilled } from '../hooks/useFilled';
import { useIntoView } from '../hooks/useIntoView';
import { useLoad, type Loaded } from '../hooks/useLoad';
import ErrorBanner from './ErrorBanner';
import ModelChecklist from './ModelChecklist';
import Total from './Total';
import { useConfirm } from './confirm';
import { DURATION_OPTIONS, allowedLabel, budgetState, budgetUsedPercent, durationLabel, formFromLimits, limitsFromForm, resetsIn, type LimitsForm } from './limits';
import { formatTotal } from '../money';
import '../management.css';

interface Props {
  /** Prefix for data-testids, e.g. `org-limits`. */
  testid: string;
  /** Whose limits these are: another target is another editor, never this one with its old numbers. */
  of: string;
  title: string;
  /** Resolves to null when none are set. */
  load: (signal: AbortSignal) => Promise<EntityLimits | null>;
  save: (input: LimitsInput) => Promise<EntityLimits>;
  remove: () => Promise<unknown>;
  resetSpend: () => Promise<EntityLimits>;
  /** Every model there is, for the allowlist: not only the ones allowed now. */
  models: Loaded<ModelInfo[]>;
  readOnly?: boolean;
  /** What holds once they are removed, when something does: said before they go. */
  afterwards?: string;
  /** What else holds whoever this is, wherever that is set. */
  besides?: ReactNode;
  /** A press somewhere else on the page led here: all of the form comes into view as soon as it is there. */
  ledTo?: boolean;
  /** Something changed on the server: what else shows these limits reads again. */
  onChange?: () => void;
}

/** Spend bar for one limits row. */
export function BudgetMeter({ limits, testid }: { limits: EntityLimits; testid?: string }) {
  const pct = budgetUsedPercent(limits);
  return (
    <div className="mg-meter" data-testid={testid}>
      <div className="mg-meter-text">
        <span data-testid={testid ? `${testid}-spend` : undefined}><Total usd={limits.spend_usd} /></span>
        <span className="mg-muted"> of {limits.max_budget_usd == null ? 'no cap' : formatTotal(limits.max_budget_usd)}</span>
        <span className="mg-muted"> · {durationLabel(limits.budget_duration)}</span>
        {limits.follows_default && <span className="mg-muted"> · the gateway&apos;s default</span>}
        {limits.budget_reset_at && <span className="mg-muted"> · {resetsIn(limits.budget_reset_at)}</span>}
      </div>
      {pct !== null && (
        <div className="mg-meter-track">
          <div className={`mg-meter-fill mg-${budgetState(limits)}`} style={{ width: `${pct}%` }} />
        </div>
      )}
    </div>
  );
}

/** One entity's budget and limits: read first, then changed. Nothing can be saved over limits that could not be read. */
export default function LimitsEditor(props: Props) {
  return <Editor key={props.of} {...props} />;
}

function Editor(props: Props) {
  const { testid, title } = props;
  // Counted up once they are removed, to read again: a default may hold from then on.
  const [removals, setRemovals] = useState(0);
  const limits = useLoad(`limits:${removals}`, props.load);
  if (limits.data === undefined) {
    return (
      // As tall as the form will be: nothing below it moves once it is there.
      <div className="mg-card limits-loading" data-testid={testid}>
        <div className="mg-card-head"><h3>{title}</h3></div>
        {limits.loading && <div className="mg-muted">Loading…</div>}
        <ErrorBanner error={limits.error} testid={`${testid}-error`} onRetry={limits.reload} />
      </div>
    );
  }
  // Until that is read, the form that was there stays, and nothing in it can be pressed.
  const shown = limits.pending ? removals - 1 : removals;
  return <LimitsForm key={shown} {...props} current={limits.data} reading={limits.pending} onRemoved={() => setRemovals(n => n + 1)} />;
}

interface FormProps extends Props {
  current: EntityLimits | null;
  /** They were removed, and what holds now is being read. */
  reading: boolean;
  onRemoved: () => void;
}

function LimitsForm({ testid, title, load, save, remove, resetSpend, models, readOnly, afterwards, besides, ledTo, onChange, onRemoved, reading, current: read }: FormProps) {
  const [current, setCurrent] = useState(read);
  const { form, setForm, refill, save: saveForm } = useFilled(() => formFromLimits(read));
  const change = useAction();
  const confirm = useConfirm();
  const card = useIntoView<HTMLDivElement>(ledTo ? title : '');

  const set = (patch: Partial<LimitsForm>) => setForm(f => ({ ...f, ...patch }));
  // One no longer served stays listed, so that it can be unticked.
  const served = models.data?.map(m => m.id) ?? [];
  const listed = [...served, ...(form.allowedModels ?? []).filter(id => !served.includes(id))];

  const busy = change.busy || reading;
  const fixed = readOnly || reading;
  const onSave = () => {
    const body = limitsFromForm(form);
    if (typeof body === 'string') return change.setError(body);
    let stored = current;
    const shown = (now: EntityLimits | null) => {
      setCurrent(stored = now);
      return formFromLimits(now);
    };
    void change.run(() => saveForm(
      async () => shown(await load(new AbortController().signal)),
      async () => {
        // The PUT clears what it isn't sent, and this page has no field for that.
        const after = shown(await save({ ...body, metadata: (stored?.metadata ?? null) as LimitsInput['metadata'] }));
        onChange?.();
        return after;
      },
    ), { done: `${title} saved` });
  };

  const onReset = async () => {
    const yes = await confirm({
      title: `Reset the spend of “${title}”?`,
      body: `The ${current ? formatTotal(current.spend_usd) : 'spend'} counted against this budget goes back to $0.00, so all of it can be spent again. The charges stay in the spend log.`,
      action: 'Reset spend',
    });
    if (yes) void change.run(async () => {
      const now = await resetSpend();
      setCurrent(now);
      refill(formFromLimits(now));
      onChange?.();
    }, { done: 'Spend reset' });
  };

  const onRemove = async () => {
    const yes = await confirm({
      title: `Remove “${title}”?`,
      body: `Its budget, spend so far, rate limits and model allowlist are deleted, and stop holding anything back at once.${afterwards ? ` ${afterwards}` : ''}`,
      action: 'Remove limits',
    });
    if (yes && await change.run(remove, { done: `${title} removed` })) {
      onChange?.();
      onRemoved();
    }
  };

  const text = (key: 'maxBudget' | 'softBudget' | 'rpm' | 'maxParallel', label: string, tid: string, placeholder: string, inputMode: 'decimal' | 'numeric') => (
    <label>
      <span>{label}</span>
      <input className="input" inputMode={inputMode} placeholder={placeholder} value={form[key]} disabled={fixed}
        data-testid={`${testid}-${tid}`} onChange={e => set({ [key]: e.target.value })} />
    </label>
  );

  return (
    <div ref={card} className="mg-card" data-testid={testid}>
      <div className="mg-card-head">
        <h3>{title}</h3>
        <span className={current && !reading ? 'badge healthy' : 'badge'} data-testid={`${testid}-state`}>{reading ? 'reading…' : current ? (current.follows_default ? 'the default' : 'limits set') : 'no limits'}</span>
      </div>
      <ErrorBanner error={change.error} testid={`${testid}-error`} />
      {current?.follows_default && !readOnly && (
        <p className="mg-hint" data-testid={`${testid}-default`}>
          This is the gateway&apos;s default, which its settings change for everyone who follows it. What is saved here takes its place, budget and all.
        </p>
      )}
      {besides}
      {current && !reading && <BudgetMeter limits={current} testid={`${testid}-meter`} />}
      {current?.soft_budget_alerted_at && (
        <div className="mg-muted mg-small" data-testid={`${testid}-alerted`}>Soft budget crossed {new Date(current.soft_budget_alerted_at).toLocaleString()}</div>
      )}
      {current?.hard_budget_alerted_at && <div className="mg-muted mg-small" data-testid={`${testid}-spent`}>Max budget used up {new Date(current.hard_budget_alerted_at).toLocaleString()}</div>}
      <div className="mg-form-grid">
        {text('maxBudget', 'Max budget (USD)', 'max', 'unlimited', 'decimal')}
        {text('softBudget', 'Soft budget alert (USD)', 'soft', 'none', 'decimal')}
        <label>
          <span>Budget window</span>
          <select className="input" value={form.duration} disabled={fixed} data-testid={`${testid}-duration`} onChange={e => set({ duration: e.target.value })}>
            {DURATION_OPTIONS.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}
            {form.duration && !DURATION_OPTIONS.some(o => o.value === form.duration) && <option value={form.duration}>{form.duration}</option>}
          </select>
        </label>
        {text('rpm', 'Requests / minute', 'rpm', 'unlimited', 'numeric')}
        {text('maxParallel', 'Max parallel requests', 'parallel', 'unlimited', 'numeric')}
      </div>
      {current && form.duration !== (current.budget_duration ?? '') && (
        <p className="note-warn" data-testid={`${testid}-fresh`}>Another window starts afresh: what was spent so far no longer counts against this budget.</p>
      )}
      <details className="mg-models">
        <summary data-testid={`${testid}-allowed`}>Model allowlist: {allowedLabel(form.allowedModels)}</summary>
        <ErrorBanner error={models.error} testid={`${testid}-models-error`} onRetry={models.reload} />
        <label className="toggle-row">
          <input type="checkbox" data-testid={`${testid}-only`} checked={form.allowedModels !== null} disabled={fixed} onChange={e => set({ allowedModels: e.target.checked ? [] : null })} />
          Allow only the models ticked here
        </label>
        {form.allowedModels?.length === 0 && <p className="note-warn">None is ticked, so no model can be used.</p>}
        {models.data && (
          <ModelChecklist testid={`${testid}-model`} ids={listed} chosen={form.allowedModels ?? []} disabled={fixed} onChange={allowedModels => set({ allowedModels })}
            note={id => (served.includes(id) ? undefined : 'no longer served')} />
        )}
      </details>
      {!readOnly && (
        <div className="mg-actions">
          <button type="button" className="btn btn-primary" disabled={busy} data-testid={`${testid}-save`} onClick={onSave}>Save limits</button>
          {current && (
            <>
              <button type="button" className="btn btn-secondary" disabled={busy} data-testid={`${testid}-reset`} onClick={() => void onReset()}>Reset spend</button>
              {!current.follows_default && <button type="button" className="btn btn-danger" disabled={busy} data-testid={`${testid}-remove`} onClick={() => void onRemove()}>Remove limits</button>}
            </>
          )}
        </div>
      )}
    </div>
  );
}
