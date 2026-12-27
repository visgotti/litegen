import type { ReactNode } from 'react';
import type { KeyForm } from '../pages/key-form';
import ScopePresetPicker from './ScopePresetPicker';

/** What an API key is made and edited with. Test ids start with `tid`. */
export default function KeyFields({ tid, form, onChange, canGrantAdmin }: {
  tid: string;
  form: KeyForm;
  onChange: (form: KeyForm) => void;
  /** Whether to offer the presets with the admin scope. */
  canGrantAdmin: boolean;
}) {
  const set = (patch: Partial<KeyForm>) => onChange({ ...form, ...patch });
  const field = (label: ReactNode, id: string, key: 'name' | 'quota' | 'rpm' | 'expires' | 'scopes' | 'webhook', rest: React.InputHTMLAttributes<HTMLInputElement>) => (
    <label>
      <span>{label}</span>
      <input className="input" data-testid={`${tid}-${id}`} value={form[key]} {...rest}
        onChange={e => set(key === 'scopes' ? { scopes: e.target.value, preset: 'custom' } : { [key]: e.target.value })} />
    </label>
  );
  return (
    <>
      <div className="mg-form-grid">
        {field('Name', 'name', 'name', { placeholder: 'production', required: true })}
        {field('Quota (USD)', 'token-quota', 'quota', { placeholder: 'unlimited', inputMode: 'decimal' })}
        {field('Requests / minute', 'rpm-limit', 'rpm', { placeholder: 'unlimited', inputMode: 'numeric' })}
        {field('Expires', 'expires', 'expires', { type: 'datetime-local' })}
      </div>
      <ScopePresetPicker preset={form.preset} canGrantAdmin={canGrantAdmin} testId={`${tid}-preset`}
        onPick={(preset, scopes) => set({ preset, scopes: scopes ?? form.scopes })} />
      <div className="mg-form-grid">
        {field('Scopes (comma-separated)', 'scopes', 'scopes', { placeholder: 'generate', required: true })}
        {field('Webhook URL', 'webhook-url', 'webhook', { placeholder: 'https://… (optional)', inputMode: 'url' })}
      </div>
    </>
  );
}
