import { useState, type FormEvent, type ReactNode } from 'react';
import type { GatewaySettingsView } from '@litegen/sdk';
import AccessFields from '../../components/AccessFields';
import ErrorBanner from '../../components/ErrorBanner';
import { describeAccess } from '../../components/access';
import { useConfirm } from '../../components/confirm';
import { cacheSummary, defaultBudget, settingsFormOf, settingsUpdate, type RuntimeForm, type SettingsForm as Form } from '../../components/gateway-settings';
import { useAction } from '../../hooks/useAction';
import { useFilled } from '../../hooks/useFilled';
import { useLoad, type Loaded } from '../../hooks/useLoad';
import { client } from '../../sdk-client';

/** The settings of the whole gateway: read first, then changed. Nothing can be saved over settings that could not be read. */
export default function SettingsTab() {
  const settings = useLoad('settings', signal => client.admin.settings.get(signal));
  return (
    <div className="mg-card">
      <div className="mg-card-head">
        <h3>Gateway settings</h3>
        {settings.data && <span className="mg-muted" data-testid="gateway-effective-markup">effective markup {settings.data.effective_cost_markup_percent}%</span>}
      </div>
      {settings.loading && <div className="mg-muted">Loading…</div>}
      {!settings.data && <ErrorBanner error={settings.error} testid="gateway-settings-error" onRetry={settings.reload} />}
      {settings.data && <SettingsForm settings={settings} view={settings.data} />}
    </div>
  );
}

function SettingsForm({ settings, view }: { settings: Loaded<GatewaySettingsView>; view: GatewaySettingsView }) {
  const { form, setForm, save: saveForm } = useFilled(() => settingsFormOf(view.settings));
  const [revokedAt, setRevokedAt] = useState('');
  const change = useAction();
  const confirm = useConfirm();
  const { effective_retries: retries, effective_circuit_breaker: breaker } = view;

  const save = (e: FormEvent) => {
    e.preventDefault();
    let stored = view;
    const shown = (now: GatewaySettingsView) => {
      settings.setData(stored = now);
      return settingsFormOf(now.settings);
    };
    const { error } = settingsUpdate(form, view.settings, view.limits);
    if (error) return change.setError(error);
    void change.run(() => saveForm(
      async () => shown(await client.admin.settings.get()),
      // What this page has no field for goes as it is stored now.
      async sent => shown(await client.admin.settings.update(settingsUpdate(sent, stored.settings, stored.limits).body!)),
    ), { done: 'Settings saved' });
  };
  // Read again for the count beside it: what was typed and not saved stays.
  const clearCache = () => change.run(async () => {
    await client.cache.clear();
    settings.setData(await client.admin.settings.get());
  }, { done: 'Cache cleared' });
  const revokeLinks = async () => {
    const yes = await confirm({
      title: 'Revoke every litegen link?',
      body: 'Every link litegen signed until now, in every organization, stops working wherever it was sent. A bucket’s own links work until they expire. The files stay, and new links work.',
      action: 'Revoke links',
    });
    if (yes) void change.run(async () => setRevokedAt((await client.admin.revokeLinks()).revoked_at));
  };

  const text = (key: 'markup' | 'webhook' | 'endUserBudget' | 'endUserWindow' | 'orgBudget' | 'orgWindow', label: string, tid: string, placeholder: string) => (
    <label><span>{label}</span><input className="input" placeholder={placeholder} data-testid={`gateway-${tid}`} value={form[key]} onChange={e => setForm({ ...form, [key]: e.target.value })} /></label>
  );
  const runtime = (key: keyof RuntimeForm, label: string, tid: string, options?: Array<[string, string]>) => {
    const field = {
      className: 'input', 'data-testid': `gateway-${tid}`, value: form.runtime[key],
      onChange: (e: { target: { value: string } }) => setForm({ ...form, runtime: { ...form.runtime, [key]: e.target.value } }),
    };
    return (
      <label>
        <span>{label}</span>
        {options ? <select {...field}><option value="">Config default</option>{options.map(([v, said]) => <option key={v} value={v}>{said}</option>)}</select> : <input placeholder="config default" inputMode="numeric" {...field} />}
      </label>
    );
  };

  return (
    <form onSubmit={save}>
      <div className="mg-form-grid">
        {text('markup', 'Cost markup (%)', 'markup', 'config value')}
        {text('webhook', 'Budget alert webhook', 'webhook', 'https://…')}
        {text('endUserBudget', 'Default end-user budget (USD)', 'eu-budget', 'config value')}
        {text('endUserWindow', 'Default end-user window', 'eu-duration', 'e.g. 30d')}
        {text('orgBudget', 'Budget of an organization without limits (USD)', 'org-budget', 'config value')}
        {text('orgWindow', 'Its window', 'org-duration', 'e.g. 30d')}
      </div>
      <p className="mg-hint" data-testid="gateway-effective-budgets">
        In force: {defaultBudget(view.effective_default_org_budget)} for an organization without limits, {defaultBudget(view.effective_default_end_user_budget)} for
        an end user without any.
      </p>
      <p className="mg-hint">
        A default holds for whoever has no limits of their own (but not for the organization a single-tenant gateway runs on), and
        a change of it at once. An organization&apos;s counts what it runs on this gateway&apos;s vendor keys; with 0, it needs vendor keys of
        its own. Where anybody may sign up, each new account has it once more, so only 0 bounds them all together.
      </p>

      <Group title="Provider credentials at rest">
        <p className="mg-hint">
          A runtime provider config&apos;s keys are always encrypted. On, its header values and the user info in its
          URLs are encrypted with them (needs <code>LITEGEN__SECRETS_KEY</code>). Turn it on once every replica runs
          this version, and off before a rollback.
        </p>
        <div className="mg-form-grid">
          <label>
            <span>Encrypt header values and URL user info</span>
            <select className="input" value={form.seal} data-testid="gateway-encrypt-credentials" onChange={e => setForm({ ...form, seal: e.target.value as Form['seal'] })}>
              <option value="">Off (the default)</option>
              <option value="on">On</option>
            </select>
          </label>
        </div>
      </Group>

      <Group title="Stored files">
        <p className="mg-hint" data-testid="gateway-effective-access">Apps with no setting of their own: {describeAccess(view.effective_storage_access)}</p>
        <div className="mg-form-grid">
          <AccessFields tid="gateway-access" form={form.access} onChange={access => setForm({ ...form, access })} fallback="Config default" whose="its app" />
        </div>
        <div className="row-actions">
          <button type="button" className="btn btn-danger" data-testid="gateway-revoke-links" disabled={change.busy} onClick={() => void revokeLinks()}>Revoke all litegen links</button>
          {revokedAt && <span className="mg-muted" data-testid="gateway-revoked-at">Every litegen link issued before {new Date(revokedAt).toLocaleString()} is refused.</span>}
        </div>
      </Group>

      <Group title="Cache">
        <p className="mg-hint" data-testid="gateway-cache-effective">{cacheSummary(view.effective_cache, view.cache_entries)}</p>
        <div className="mg-form-grid">
          {runtime('cacheEnabled', 'Image answers cached', 'cache-enabled', [['on', 'On'], ['off', 'Off']])}
          {runtime('cacheTtl', 'Kept for (seconds)', 'cache-ttl')}
          {runtime('cacheMaxItems', 'At most (answers)', 'cache-size')}
          {runtime('cacheMaxBytes', 'Memory, each replica (bytes)', 'cache-max-bytes')}
          {runtime('cacheChargeHits', 'Charge cache hits', 'cache-charge-hits', [['on', "On: a hit is charged the cached answer's price"], ['off', 'Off: a hit is free']])}
        </div>
        <p className="mg-muted mg-small">Off makes a cache hit free, as LiteLLM does; either way the log marks it.</p>
        <button type="button" className="btn btn-secondary" data-testid="gateway-cache-clear" disabled={change.busy} onClick={() => void clearCache()}>Clear cache</button>
      </Group>

      <Group title="Retries and timeouts">
        <p className="mg-hint" data-testid="gateway-retry-effective">
          {retries.max_retries} {retries.max_retries === 1 ? 'retry' : 'retries'} · waits up to {retries.backoff_ms} ms, doubling, at most {retries.max_backoff_ms} ms · vendor
          calls end after {view.effective_vendor_timeout_seconds} s
        </p>
        <div className="mg-form-grid">
          {runtime('retries', 'Retries', 'retries')}
          {runtime('backoffMs', 'First backoff (ms)', 'backoff')}
          {runtime('maxBackoffMs', 'Longest backoff (ms)', 'max-backoff')}
          {runtime('vendorTimeout', 'Vendor timeout (seconds)', 'vendor-timeout')}
        </div>
      </Group>

      <Group title="Circuit breaker">
        <p className="mg-hint" data-testid="gateway-breaker-effective">a model is left alone after {breaker.threshold} failures in a row, for {breaker.open_for_seconds} s</p>
        <div className="mg-form-grid">
          {runtime('breakerThreshold', 'Failures to open', 'breaker-threshold')}
          {runtime('breakerOpenFor', 'Open for (seconds)', 'breaker-open-for')}
        </div>
      </Group>

      <ErrorBanner error={change.error} testid="gateway-settings-error" />
      <button type="submit" className="btn btn-primary" data-testid="gateway-settings-save" disabled={change.busy}>Save settings</button>
    </form>
  );
}

function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="page-section">
      <h3>{title}</h3>
      {children}
    </section>
  );
}
