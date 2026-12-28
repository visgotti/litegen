import { useState, type ReactNode } from 'react';
import { Link } from 'react-router-dom';
import type { EntityLimits, LimitsInput, ModelInfo } from '@litegen/sdk';
import { saidWhere, useAction } from '../hooks/useAction';
import { useFilled } from '../hooks/useFilled';
import { useIntoView } from '../hooks/useIntoView';
import { useLoad, type Loaded } from '../hooks/useLoad';
import Card from './Card';
import ErrorBanner from './ErrorBanner';
import Field from './Field';
import Meter from './Meter';
import ModelChecklist from './ModelChecklist';
import Total from './Total';
import When from './When';
import { useConfirm } from './confirm';
import { DURATION_OPTIONS, allowedLabel, durationLabel, formFromLimits, limitsFromForm, type LimitsForm } from './limits';
import { useCan } from './useCan';
import { formatTotal } from '../money';

interface Props {
  /** Prefix for data-testids, e.g. `org-limits`. */
  testid: string;
  /** Whose limits these are: another target is another editor, never this one with its old numbers. */
  of: string;
  /** Whose limits they are: over the form, and wherever something is asked or said about them. */
  title: string;
  /** Where there are several to choose from: the choice, and what then stands over it. */
  whose?: { over: string; choice: ReactNode };
  /** Resolves to null when none are set. */
  load: (signal: AbortSignal) => Promise<EntityLimits | null>;
  save: (input: LimitsInput) => Promise<EntityLimits>;
  remove: () => Promise<unknown>;
  resetSpend: () => Promise<EntityLimits>;
  /** Every model there is, for the allowlist: not only the ones allowed now. */
  models: Loaded<ModelInfo[]>;
  /** Whether alerts go anywhere, for whoever may know (`useAlerts`). */
  alerts?: boolean;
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

/** How much of a budget is spent, in words and as a bar: a limits row's, or whatever else has an end. */
export function BudgetMeter({ limits, testid }: {
  limits: Pick<EntityLimits, 'spend_usd' | 'max_budget_usd' | 'soft_budget_usd' | 'budget_duration' | 'budget_reset_at' | 'follows_default'>;
  testid?: string;
}) {
  return (
    <div className="meter" data-testid={testid}>
      <div>
        <span data-testid={testid ? `${testid}-spend` : undefined}><Total usd={limits.spend_usd} /></span>
        <span className="muted"> of {limits.max_budget_usd == null ? 'no cap' : formatTotal(limits.max_budget_usd)}</span>
        <span className="muted"> · {durationLabel(limits.budget_duration)}</span>
        {limits.follows_default && <span className="muted"> · the gateway’s default</span>}
        {limits.budget_reset_at && <span className="muted"> · resets <When at={limits.budget_reset_at} as="in" /></span>}
      </div>
      <Meter of={limits} />
    </div>
  );
}

/** Whom a soft alert tells: whoever runs the gateway, and nobody while its settings have no address for it. */
function TellsWhom({ alerts }: Pick<Props, 'alerts'>) {
  if (!useCan()('system:config')) return 'Tells whoever runs this gateway, at the address in its settings.';
  return <>Goes to the <Link to="/gateway?tab=settings">alert webhook</Link>{alerts === false ? ': none is set, so nobody is told.' : ' of this gateway.'}</>;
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
      <Card className="limits-loading" title={props.whose?.over ?? title} beside={props.whose?.choice} testid={testid}>
        {limits.loading && <div className="muted">Loading…</div>}
        <ErrorBanner error={limits.error} testid={`${testid}-error`} onRetry={limits.reload} />
      </Card>
    );
  }
  // Until that is read, the form that was there stays, and nothing in it can be pressed.
  const shown = limits.pending ? removals - 1 : removals;
  return <LimitsForm key={shown} {...props} current={limits.data} reading={limits.pending} onRemoved={() => setRemovals(n => n + 1)} />;
}

/** The form's fields, by the API's names for them. */
const PARAMS = { maxBudget: 'max_budget_usd', softBudget: 'soft_budget_usd', duration: 'budget_duration', rpm: 'rpm_limit', maxParallel: 'max_parallel_requests', allowedModels: 'allowed_models' } as const;

interface FormProps extends Props {
  current: EntityLimits | null;
  /** They were removed, and what holds now is being read. */
  reading: boolean;
  onRemoved: () => void;
}

function LimitsForm({ testid, title, whose, load, save, remove, resetSpend, models, alerts, readOnly, afterwards, besides, ledTo, onChange, onRemoved, reading, current: read }: FormProps) {
  const [current, setCurrent] = useState(read);
  const { form, setForm, refill, save: saveForm } = useFilled(() => formFromLimits(read));
  const change = useAction();
  const { at, over } = saidWhere(change, Object.values(PARAMS));
  const confirm = useConfirm();
  const card = useIntoView<HTMLElement>(ledTo ? title : '');

  const set = (patch: Partial<LimitsForm>) => setForm(f => ({ ...f, ...patch }));
  const named = `the ${title.charAt(0).toLowerCase()}${title.slice(1)}`;
  // One no longer served stays listed, so that it can be unticked.
  const served = models.data?.map(m => m.id) ?? [];
  const listed = [...served, ...(form.allowedModels ?? []).filter(id => !served.includes(id))];
  // Nobody asked for them: whoever is signed in may not list them.
  const unlisted = !models.data && !models.loading && !models.error;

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
      title: 'Reset the spend?',
      body: `The ${current ? formatTotal(current.spend_usd) : 'spend'} counted against ${named} goes back to $0.00, so all of it can be spent again. The charges stay in the spend log.`,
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
      title: `Remove ${named}?`,
      body: `The amount, what was spent of it, the rate limits and the model allowlist are deleted, and stop holding anything back at once.${afterwards ? ` ${afterwards}` : ''}`,
      action: 'Remove limits',
    });
    if (yes && await change.run(remove, { done: `${title} removed` })) {
      onChange?.();
      onRemoved();
    }
  };

  const text = (key: 'maxBudget' | 'softBudget' | 'rpm' | 'maxParallel', label: string, tid: string, placeholder: string, inputMode: 'decimal' | 'numeric', note?: ReactNode) => (
    <Field label={label} error={at(PARAMS[key])} note={note}>
      <input className="input" inputMode={inputMode} placeholder={placeholder} aria-invalid={at(PARAMS[key]) !== '' || undefined} value={form[key]} disabled={fixed}
        data-testid={`${testid}-${tid}`} onChange={e => set({ [key]: e.target.value })} />
    </Field>
  );

  return (
    <Card ref={card} title={whose?.over ?? title} testid={testid} beside={(
      <div className="row-actions">
        {whose?.choice}
        <span className={current && !reading ? 'badge healthy' : 'badge'} data-testid={`${testid}-state`}>{reading ? 'reading…' : current ? (current.follows_default ? 'the default' : 'limits set') : 'no limits'}</span>
      </div>
    )}>
      <ErrorBanner error={over} testid={`${testid}-error`} />
      {current?.follows_default && !readOnly && (
        <p className="hint" data-testid={`${testid}-default`}>
          This is the gateway’s default, which its settings change for everyone who follows it. What is saved here takes its place, budget and all.
        </p>
      )}
      {besides}
      {current && !reading && <BudgetMeter limits={current} testid={`${testid}-meter`} />}
      {current?.soft_budget_alerted_at && (
        <p className="hint" data-testid={`${testid}-alerted`}>Soft budget crossed <When at={current.soft_budget_alerted_at} /></p>
      )}
      {current?.hard_budget_alerted_at && <p className="hint" data-testid={`${testid}-spent`}>Max budget used up <When at={current.hard_budget_alerted_at} /></p>}
      <div className="form-grid">
        {text('maxBudget', 'Max budget (USD)', 'max', 'unlimited', 'decimal')}
        {text('softBudget', 'Soft budget alert (USD)', 'soft', 'none', 'decimal', <TellsWhom alerts={alerts} />)}
        <Field label="Budget window" error={at(PARAMS.duration)}>
          <select className="input" aria-invalid={at(PARAMS.duration) !== '' || undefined} value={form.duration} disabled={fixed} data-testid={`${testid}-duration`} onChange={e => set({ duration: e.target.value })}>
            {DURATION_OPTIONS.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}
            {form.duration && !DURATION_OPTIONS.some(o => o.value === form.duration) && <option value={form.duration}>{form.duration}</option>}
          </select>
        </Field>
        {text('rpm', 'Requests / minute', 'rpm', 'unlimited', 'numeric')}
        {text('maxParallel', 'Requests at once', 'parallel', 'unlimited', 'numeric')}
      </div>
      {current && form.duration !== (current.budget_duration ?? '') && (
        <p className="note-warn" data-testid={`${testid}-fresh`}>Another window starts afresh: what was spent so far no longer counts against this budget.</p>
      )}
      <details>
        <summary data-testid={`${testid}-allowed`}>Model allowlist: {allowedLabel(form.allowedModels)}</summary>
        <ErrorBanner error={models.error} testid={`${testid}-models-error`} onRetry={models.reload} />
        <label className="toggle-row">
          <input type="checkbox" data-testid={`${testid}-only`} checked={form.allowedModels !== null} disabled={fixed} onChange={e => set({ allowedModels: e.target.checked ? [] : null })} />
          Allow only the models ticked here
        </label>
        {form.allowedModels?.length === 0 && <p className="note-warn">None is ticked, so no model can be used.</p>}
        {unlisted && <p className="hint">Which models there are takes a key with the <code>generate</code> or <code>read</code> scope.</p>}
        {(models.data || (unlisted && listed.length > 0)) && (
          <ModelChecklist testid={`${testid}-model`} ids={listed} chosen={form.allowedModels ?? []} disabled={fixed} onChange={allowedModels => set({ allowedModels })}
            note={id => (unlisted || served.includes(id) ? undefined : 'no longer served')} />
        )}
      </details>
      <ErrorBanner error={at(PARAMS.allowedModels)} testid={`${testid}-allowed-error`} />
      {!readOnly && (
        <div className="form-actions">
          <button type="button" className="btn btn-primary" disabled={busy} data-testid={`${testid}-save`} onClick={onSave}>Save limits</button>
          {current && (
            <>
              <button type="button" className="btn" disabled={busy} data-testid={`${testid}-reset`} onClick={() => void onReset()}>Reset spend</button>
              {!current.follows_default && <button type="button" className="btn btn-danger" disabled={busy} data-testid={`${testid}-remove`} onClick={() => void onRemove()}>Remove limits</button>}
            </>
          )}
        </div>
      )}
    </Card>
  );
}
