import { copyText } from './copy-text';
import { showToast } from './toast-store';

/** Copies `text`, and says so: "Copied the link". */
export default function CopyButton({ text, what, label = 'Copy', testid, small }: {
  text: string;
  /** What it is, as in "the link". */
  what: string;
  label?: string;
  testid?: string;
  small?: boolean;
}) {
  const copy = async (from: HTMLElement) => {
    if (await copyText(text, from)) showToast(`Copied ${what}`);
    else showToast(`Could not copy ${what}: select it and copy it yourself`, 'error');
  };
  return (
    <button type="button" className={small ? 'btn btn-secondary btn-small' : 'btn btn-secondary'} data-testid={testid} title={`Copy ${what}`}
      onClick={e => void copy(e.currentTarget)}>
      {label}
    </button>
  );
}
