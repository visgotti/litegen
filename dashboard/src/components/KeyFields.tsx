import type { ReactNode } from 'react';
import { Link } from 'react-router-dom';
import { saidWhere, type Action } from '../hooks/useAction';
import type { KeyForm } from '../pages/key-form';
import ErrorBanner from './ErrorBanner';
import Field from './Field';
import ScopePresetPicker from './ScopePresetPicker';

/** The fields, by the API's names for them. */
const PARAMS = { name: 'name', quota: 'token_quota', rpm: 'rpm_limit', expires: 'expires_at', scopes: 'scopes', webhook: 'webhook_url' } as const;

/** What an API key is made and edited with, and why the last save of it was refused. Test ids start with `tid`. */
export default function KeyFields({ tid, form, onChange, canGrantAdmin, save, id }: {
  tid: string;
  /** The key's own, once there is one. */
  id?: string;
  form: KeyForm;
  onChange: (form: KeyForm) => void;
  /** Whether to offer the presets with the admin scope. */
  canGrantAdmin: boolean;
  save: Action;
}) {
  const { at, over } = saidWhere(save, Object.values(PARAMS));
  const set = (patch: Partial<KeyForm>) => onChange({ ...form, ...patch });
  const field = (label: ReactNode, name: string, key: keyof typeof PARAMS, rest: React.InputHTMLAttributes<HTMLInputElement>, note?: ReactNode) => (
    <Field label={label} error={at(PARAMS[key])} note={note}>
      <input className="input" data-testid={`${tid}-${name}`} aria-invalid={at(PARAMS[key]) !== '' || undefined} value={form[key]} {...rest}
        onChange={e => set(key === 'scopes' ? { scopes: e.target.value, preset: 'custom' } : { [key]: e.target.value })} />
    </Field>
  );
  return (
    <>
      <div className="form-grid">
        {field('Name', 'name', 'name', { placeholder: 'production', required: true })}
        {field('Quota for its whole life (USD)', 'token-quota', 'quota', { placeholder: 'unlimited', inputMode: 'decimal' },
          <>For so much a month, <Link to={id ? `/budgets?key=${id}` : '/budgets'}>set a budget</Link>.</>)}
        {field('Requests / minute', 'rpm-limit', 'rpm', { placeholder: 'unlimited', inputMode: 'numeric' })}
        {field('Expires', 'expires', 'expires', { type: 'datetime-local' })}
      </div>
      <ScopePresetPicker preset={form.preset} canGrantAdmin={canGrantAdmin} testId={`${tid}-preset`}
        onPick={(preset, scopes) => set({ preset, scopes: scopes ?? form.scopes })} />
      <div className="form-grid">
        {field('Scopes (comma-separated)', 'scopes', 'scopes', { placeholder: 'generate', required: true })}
        {field('Webhook URL', 'webhook-url', 'webhook', { placeholder: 'https://… (optional)', inputMode: 'url' })}
      </div>
      <ErrorBanner error={over} testid={`${tid}-error`} />
    </>
  );
}
