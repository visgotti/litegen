import { useTenant } from '../context/tenant';
import { passwordHint } from '../pages/auth-config';
import Field from './Field';

/** A new password, typed twice, with the length the server asks for (it judges the rest, in its words). */
export default function NewPassword({ tid, label, confirmLabel, value, again, onChange, onAgain }: {
  tid: string;
  label: string;
  confirmLabel: string;
  value: string;
  again: string;
  onChange: (password: string) => void;
  onAgain: (password: string) => void;
}) {
  const { config } = useTenant();
  const hint = passwordHint(config);
  const input = { className: 'input', type: 'password', autoComplete: 'new-password', placeholder: '••••••••••••', required: true } as const;
  return (
    <>
      <Field label={<>{label}{hint && <> <span data-testid={`${tid}-password-hint`}>({hint})</span></>}</>}>
        <input {...input} data-testid={`${tid}-password`} minLength={config.password_min_length} value={value}
          onChange={e => onChange(e.target.value)} />
      </Field>
      <Field label={confirmLabel}>
        <input {...input} data-testid={`${tid}-confirm-password`} value={again} onChange={e => onAgain(e.target.value)} />
      </Field>
    </>
  );
}
