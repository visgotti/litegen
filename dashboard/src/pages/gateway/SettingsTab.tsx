import { useState, type FormEvent } from 'react';
import type { GatewaySettingsView } from '@litegen/sdk';
import AccessFields from '../../components/AccessFields';
import Card from '../../components/Card';
import ErrorBanner from '../../components/ErrorBanner';
import Field from '../../components/Field';
import When from '../../components/When';
import { describeAccess } from '../../components/access';
import { useConfirm } from '../../components/confirm';
import { cacheSummary, defaultBudget, settingsFormOf, settingsUpdate, type RuntimeForm, type SettingsForm as Form } from '../../components/gateway-settings';
import { webhookAnswer } from '../../components/webhook-answer';
import { lengthText, tookText } from '../../dates';
import { useAction } from '../../hooks/useAction';
import { useFilled } from '../../hooks/useFilled';
import { useLoad, type Loaded } from '../../hooks/useLoad';
import { client } from '../../sdk-client';

/** What a field left blank follows: `litegen.yaml`, or what LiteGen does by itself. */
const DEFAULT = 'Config default';

/** The settings of the whole gateway: read first, then changed. Nothing can be saved over settings that could not be read. */
export default function SettingsTab() {
  const settings = useLoad('settings', signal => client.admin.settings.get(signal));
  return (
    <>
      {settings.loading && <div className="loading">Loading…</div>}
      {!settings.data && <ErrorBanner error={settings.error} testid="gateway-settings-error" onRetry={settings.reload} />}
      {settings.data && <SettingsForm settings={settings} view={settings.data} />}
    </>
  );
}

function SettingsForm({ settings, view }: { settings: Loaded<GatewaySettingsView>; view: GatewaySettingsView }) {
  const { form, setForm, save: saveForm } = useFilled(() => settingsFormOf(view.settings));
  const [revokedAt, setRevokedAt] = useState('');
  // What the alerts' receiver answered when it was tried.
  const [tried, setTried] = useState<ReturnType<typeof webhookAnswer> | null>(null);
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
      title: 'Revoke every link LiteGen signed?',
      body: 'All of them, in every organization, stop working wherever they were sent. A bucket’s own links work until they expire. The files stay, and new links work.',
      action: 'Revoke links',
    });
    if (yes) void change.run(async () => setRevokedAt((await client.admin.revokeLinks()).revoked_at));
  };

  // A test goes to the address that is saved, so not while another one stands here.
  const mayTry = form.webhook.trim() !== '' && form.webhook.trim() === view.settings.alert_webhook_url;
  const tryAlerts = () => change.run(async () => setTried(webhookAnswer(await client.admin.testAlert())));

  const text = (key: 'markup' | 'webhook' | 'endUserBudget' | 'endUserWindow' | 'orgBudget' | 'orgWindow', label: string, tid: string, placeholder: string) => (
    <Field label={label}><input className="input" placeholder={placeholder} data-testid={`gateway-${tid}`} value={form[key]} onChange={e => setForm({ ...form, [key]: e.target.value })} /></Field>
  );
  const runtime = (key: keyof RuntimeForm, label: string, tid: string, options?: Array<[string, string]>) => {
    const field = {
      className: 'input', 'data-testid': `gateway-${tid}`, value: form.runtime[key],
      onChange: (e: { target: { value: string } }) => setForm({ ...form, runtime: { ...form.runtime, [key]: e.target.value } }),
    };
    return (
      <Field label={label}>
        {options ? <select {...field}><option value="">{DEFAULT}</option>{options.map(([v, said]) => <option key={v} value={v}>{said}</option>)}</select> : <input placeholder={DEFAULT} inputMode="numeric" {...field} />}
      </Field>
    );
  };

  return (
    <form onSubmit={save}>
      <Card title="Prices and alerts" about={<>
        The markup goes on top of what a provider charges. Alerts tell of a budget that is reached, a provider that refuses its key or has no
        credit for it, and a store that takes no files: the address of a Slack or Discord webhook works as it is.
      </>}>
        <div className="form-grid">
          {text('markup', 'Cost markup (%)', 'markup', DEFAULT)}
          {text('webhook', 'Alert webhook', 'webhook', 'https://…')}
          <div className="row-actions">
            <button type="button" className="btn" data-testid="gateway-alert-test" disabled={change.busy || !mayTry} title={mayTry ? undefined : 'Save an address first'} onClick={() => void tryAlerts()}>Send a test alert</button>
            {tried && <span className={tried.ok ? 'said-yes' : 'said-no'} data-testid="gateway-alert-test-result">{tried.text}</span>}
          </div>
        </div>
        <p className="hint" data-testid="gateway-effective-markup">In force: a markup of {view.effective_cost_markup_percent}%.</p>
      </Card>

      <Card title="Default budgets" about={<>
        For whoever has no limits of their own, from the next request on. An organization’s counts what it runs on this gateway’s provider keys, so with 0
        it needs keys of its own; the one a single-tenant gateway runs on has none. Where anybody may sign up, each new account has it once more:
        only 0 bounds them all together.
      </>}>
        <div className="form-grid">
          {text('orgBudget', 'An organization (USD)', 'org-budget', DEFAULT)}
          {text('orgWindow', 'Its window', 'org-duration', 'e.g. 30d')}
          {text('endUserBudget', 'An end user (USD)', 'eu-budget', DEFAULT)}
          {text('endUserWindow', 'Their window', 'eu-duration', 'e.g. 30d')}
        </div>
        <p className="hint" data-testid="gateway-effective-budgets">
          In force: {defaultBudget(view.effective_default_org_budget)} for an organization, {defaultBudget(view.effective_default_end_user_budget)} for an end user.
        </p>
      </Card>

      <Card title="Stored files" about={<span data-testid="gateway-effective-access">For applications with no setting of their own. In force: {describeAccess(view.effective_storage_access)}</span>}>
        <div className="form-grid">
          <AccessFields tid="gateway-access" form={form.access} onChange={access => setForm({ ...form, access })} fallback={DEFAULT} whose="its application" />
        </div>
        <div className="row-actions">
          <button type="button" className="btn btn-danger" data-testid="gateway-revoke-links" disabled={change.busy} onClick={() => void revokeLinks()}>Revoke all links</button>
          {revokedAt && <span className="muted small" data-testid="gateway-revoked-at">Every link LiteGen signed before <When at={revokedAt} /> is refused.</span>}
        </div>
      </Card>

      <Card title="Cache" about={<span data-testid="gateway-cache-effective">{cacheSummary(view.effective_cache, view.cache_entries)}</span>}
        beside={<button type="button" className="btn btn-small" data-testid="gateway-cache-clear" disabled={change.busy} onClick={() => void clearCache()}>Clear cache</button>}>
        <div className="form-grid">
          {runtime('cacheEnabled', 'Image answers cached', 'cache-enabled', [['on', 'On'], ['off', 'Off']])}
          {runtime('cacheTtl', 'Answers kept for (seconds)', 'cache-ttl')}
          {runtime('cacheMaxItems', 'Answers at most', 'cache-size')}
          {runtime('cacheMaxBytes', 'Memory, each replica (bytes)', 'cache-max-bytes')}
          {runtime('cacheChargeHits', 'Charge cache hits', 'cache-charge-hits', [['on', "On: a hit is charged the cached answer’s price"], ['off', 'Off: a hit is free']])}
        </div>
      </Card>

      <Card title="Retries and timeouts" about={(
        <span data-testid="gateway-retry-effective">
          {retries.max_retries} {retries.max_retries === 1 ? 'retry' : 'retries'} · waits up to {tookText(retries.backoff_ms)}, doubling, at most {tookText(retries.max_backoff_ms)} · a call
          to a provider ends after {lengthText(view.effective_vendor_timeout_seconds)}
        </span>
      )}>
        <div className="form-grid">
          {runtime('retries', 'Retries', 'retries')}
          {runtime('backoffMs', 'First wait (ms)', 'backoff')}
          {runtime('maxBackoffMs', 'Longest wait (ms)', 'max-backoff')}
          {runtime('vendorTimeout', 'Provider timeout (seconds)', 'vendor-timeout')}
        </div>
      </Card>

      <Card title="Circuit breaker" about={(
        <span data-testid="gateway-breaker-effective">A model is left alone after {breaker.threshold} failures in a row, for {lengthText(breaker.open_for_seconds)}.</span>
      )}>
        <div className="form-grid">
          {runtime('breakerThreshold', 'Failures in a row', 'breaker-threshold')}
          {runtime('breakerOpenFor', 'Left alone for (seconds)', 'breaker-open-for')}
        </div>
      </Card>

      <Card title="Provider keys at rest" about={<>
        A key saved here is always encrypted. On, the header values and the user info in URLs of a provider’s config are encrypted with it (needs <code>LITEGEN__SECRETS_KEY</code>).
        Turn it on once every replica runs this version, and off before a rollback.
      </>}>
        <div className="form-grid">
          <Field label="Encrypt header values and URLs">
            <select className="input" value={form.seal} data-testid="gateway-encrypt-credentials" onChange={e => setForm({ ...form, seal: e.target.value as Form['seal'] })}>
              <option value="">Off (the default)</option>
              <option value="on">On</option>
            </select>
          </Field>
        </div>
      </Card>

      <ErrorBanner error={change.error} testid="gateway-settings-error" />
      <button type="submit" className="btn btn-primary" data-testid="gateway-settings-save" disabled={change.busy}>Save settings</button>
    </form>
  );
}
