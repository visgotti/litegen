import type { ReactNode } from 'react';
import Field from './Field';
import type { AccessForm } from './access';

/** What happens to stored outputs: an application's own settings, and the gateway's for apps that have none. Test ids start with `tid`. */
export default function AccessFields({ tid, form, onChange, fallback, whose }: {
  tid: string;
  form: AccessForm;
  onChange: (form: AccessForm) => void;
  /** What a field left alone follows: "Gateway default". */
  fallback: string;
  /** "this app", or "its app": whose keys may open a file. */
  whose: string;
}) {
  const set = (patch: Partial<AccessForm>) => onChange({ ...form, ...patch });
  const select = (key: 'mode' | 'ownerScope' | 'signedLinks' | 'keepOutputs', id: string, label: ReactNode, options: Array<[string, string]>) => (
    <Field small label={label}>
      <select className="input" data-testid={`${tid}-${id}`} value={form[key]} onChange={e => set({ [key]: e.target.value })}>
        <option value="">{fallback}</option>
        {options.map(([value, text]) => <option key={value} value={value}>{text}</option>)}
      </select>
    </Field>
  );
  const number = (key: 'ttl' | 'retentionDays', id: string, label: ReactNode, placeholder: string) => (
    <Field small label={label}>
      <input className="input" inputMode="numeric" data-testid={`${tid}-${id}`} placeholder={placeholder} value={form[key]} onChange={e => set({ [key]: e.target.value })} />
    </Field>
  );
  return (
    <>
      {select('mode', 'mode', 'Links', [
        ['public', 'Public: the stored URL itself'],
        ['signed', 'Signed: links that expire'],
        ['private', "Private: litegen's file route, with a key"],
      ])}
      {select('ownerScope', 'scope', 'Who may open a file through litegen', [
        ['key', 'The key that made it'],
        ['app', `Any key of ${whose}`],
        ['org', 'Any key of the organization'],
      ])}
      {number('ttl', 'ttl', 'Signed link life (seconds)', fallback)}
      {select('signedLinks', 'signed-links', 'Who signs a signed link', [
        ['store', "The store that holds the file (a bucket's link can't be revoked)"],
        ['litegen', 'litegen, for every file (revocable)'],
      ])}
      {select('keepOutputs', 'keep', 'Keep outputs', [
        ['true', 'Keep a copy of every output'],
        ['false', "Keep nothing: images come back inline, video and 3D as the vendor's own links"],
      ])}
      {number('retentionDays', 'retention', 'Delete kept files after (days)', `${fallback}; 0 keeps them until deleted`)}
    </>
  );
}
