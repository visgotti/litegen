import { useMemo } from 'react';
import { Link } from 'react-router-dom';
import type { ModelInfo } from '@litegen/sdk';
import ErrorBanner from '../components/ErrorBanner';
import Field from '../components/Field';
import MediaBadge from '../components/MediaBadge';
import ModelDetail from '../components/ModelDetail';
import { KeyLink } from '../components/ModelUse';
import PageHead from '../components/PageHead';
import Table, { type Column } from '../components/Table';
import Tabs from '../components/Tabs';
import { capabilityLabel } from '../components/model-detail';
import { fits, offered, priceOf, rateOf } from '../components/model-list';
import { MEDIA } from '../components/requests';
import { useCan } from '../components/useCan';
import { calendarDay } from '../dates';
import { useInAddress, useNarrowed } from '../hooks/useInAddress';
import { useModels } from '../hooks/useModels';

/** Whether the model has the capability. Every model serves every flag, so one served as false is one it lacks. */
const has = (m: ModelInfo, flag: string) => (m.capabilities as Record<string, unknown>)[flag] === true;

const COLUMNS: Array<Column<ModelInfo>> = [
  { head: 'Model', sortBy: m => m.id, cell: m => <><code>{m.id}</code><div className="muted small">{m.name}</div></> },
  { head: 'Type', cell: m => <MediaBadge type={m.media_type} /> },
  { head: 'Price', sortBy: rateOf, least: true, className: 'nowrap', cell: m => <PriceOf model={m} /> },
  { head: 'Status', className: 'nowrap', phone: false, cell: m => <StatusOf model={m} /> },
  { head: 'Tags', phone: false, cell: m => (m.tags ?? []).join(', ') },
];

function PriceOf({ model }: { model: ModelInfo }) {
  const price = priceOf(model);
  if (!price) return '—';
  return <>{price.rate}{price.note && <div className="muted small">{price.note}</div>}</>;
}

/** Whether it can be used here, and when it no longer can anywhere. */
function StatusOf({ model: m }: { model: ModelInfo }) {
  return (
    <>
      {m.is_available ? <span className="badge healthy">available</span>
        // Nobody has set it up: that is no failure.
        : <span className="badge">{m.needs_setting ? 'needs setup' : 'no key'}</span>}
      {m.status === 'deprecated' && m.retires_at && <span className="badge pending" title={m.replaced_by ? `Its provider names ${m.replaced_by} in its place.` : undefined}>ends {calendarDay(m.retires_at)}</span>}
    </>
  );
}

/** The models the caller may use, those that work here first, and each in full. */
export default function Models() {
  const { data, error, loading, reload } = useModels();
  const can = useCan();
  const { get, go } = useInAddress();
  const [held, narrow] = useNarrowed(['q', 'provider', 'type', 'able', 'all']);
  const { provider } = held;
  const abilities = held.able.split(',').filter(Boolean);

  const models = useMemo(() => offered(data ?? []), [data]);
  const usable = useMemo(() => models.filter(m => m.is_available), [models]);
  // Where all of them work, or none, there is nothing to choose between.
  const some = usable.length > 0 && usable.length < models.length;
  const all = !some || held.all !== '';
  const listed = all ? models : usable;
  // Worth filtering by: the flags at least one of them has.
  const flags = useMemo(() => [...new Set(listed.flatMap(m => Object.keys(m.capabilities).filter(flag => has(m, flag))))]
    .sort((a, b) => capabilityLabel(a).localeCompare(capabilityLabel(b))), [listed]);
  const shown = listed.filter(m => (!provider || m.provider === provider) && (!held.type || m.media_type === held.type) && abilities.every(flag => has(m, flag)) && fits(m, held.q));
  const opened = data?.find(m => m.id === get('model'));
  // To whoever set it: the prices here are no longer those of the providers' own lists.
  const markup = can('system:config') ? data?.find(m => m.pricing?.markup_percent)?.pricing?.markup_percent : null;

  const toggle = (flag: string) => narrow({ able: (abilities.includes(flag) ? abilities.filter(f => f !== flag) : [...abilities, flag]).join(',') });
  const providers = [...new Set([...listed.map(m => m.provider), provider])].filter(Boolean).sort();

  return (
    <div>
      <PageHead testid="models-markup" about={markup != null && <>The prices are what is charged here: the providers’ own, with this gateway’s <Link to="/gateway?tab=settings">markup of {markup}%</Link>.</>}>
        {some && (
          <Tabs pills label="Which models" testid="models-show" value={all ? 'all' : 'usable'} onChange={which => narrow({ all: which === 'all' ? '1' : '' })}
            tabs={[{ value: 'usable', label: `Can be used here ${usable.length}` }, { value: 'all', label: `All ${models.length}` }]} />
        )}
      </PageHead>
      <ErrorBanner error={error} testid="models-error" onRetry={reload} />
      {loading && <div className="loading">Loading…</div>}
      {data?.length === 0 && (
        <p className="notice" data-testid="models-empty">No model may be used here: what the organization, its application or your budget allows leaves none.</p>
      )}
      {models.length > 0 && (
        <>
          {usable.length === 0 && (
            <p className="notice notice-warn" data-testid="models-none">No model can be used here yet: each runs on its provider’s own key, and there is none. <KeyLink>Add a provider’s key</KeyLink></p>
          )}
          {/* It narrows as one types, so it doesn't fold away on a phone as a bar with an Apply does. */}
          <div className="filter-bar open">
            <Field label="Name">
              <input className="input" type="search" placeholder="A name, or what it is for" data-testid="models-filter-text" value={held.q} onChange={e => narrow({ q: e.target.value })} />
            </Field>
            <Field label="Provider">
              <select className="input" data-testid="models-filter-provider" value={provider} onChange={e => narrow({ provider: e.target.value })}>
                <option value="">All</option>
                {providers.map(p => <option key={p} value={p}>{p}</option>)}
              </select>
            </Field>
            <Field label="Type">
              <select className="input" data-testid="models-filter-type" value={held.type} onChange={e => narrow({ type: e.target.value })}>
                <option value="">All</option>
                {MEDIA.map(({ value, label }) => <option key={value} value={value}>{label}</option>)}
              </select>
            </Field>
            <details data-testid="models-abilities">
              <summary>Abilities{abilities.length > 0 && <>: <strong>{abilities.map(capabilityLabel).join(', ')}</strong></>}</summary>
              <div className="row-actions">
                {flags.map(flag => (
                  <label key={flag} className="toggle-row">
                    <input type="checkbox" data-testid={`models-filter-capability-${flag}`} checked={abilities.includes(flag)} onChange={() => toggle(flag)} />
                    {capabilityLabel(flag)}
                  </label>
                ))}
              </div>
            </details>
          </div>
          <Table columns={COLUMNS} rows={shown} idOf={m => m.id} rowTestid={m => `model-row-${m.id}`}
            opens={{ onPress: m => go({ ...held, model: m.id }), label: m => `Details of ${m.id}`, testid: m => `model-open-${m.id}` }}
            empty={<>No models match these filters.{!all && <> <button type="button" className="link-button" data-testid="models-look-in-all" onClick={() => narrow({ all: '1' })}>Look among all {models.length}</button></>}</>} />
        </>
      )}
      {opened && <ModelDetail model={opened} onClose={() => go({ model: '' })} />}
    </div>
  );
}
