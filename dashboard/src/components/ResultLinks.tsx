import { whenText } from '../dates';
import { saveFile } from '../download';
import { isFileRoute } from '../file-route';
import { useFileLinks } from '../hooks/useApiAddress';
import CopyButton from './CopyButton';
import FileLink from './FileLink';
import { withExtension, type ResultFile } from './result-file';

const LOOK = 'btn btn-small';

/**
 * What to do with a picture or a clip once it is made: open it by itself, save
 * it, copy its address. A private application's file has no address that opens
 * for anybody, and one that wasn't kept has none at all: those are saved only.
 */
export default function ResultLinks({ file: { url, b64, mime, until, name, place }, testid, save: saveOnly }: {
  file: ResultFile;
  testid: string;
  /** Only the way to save it, where there is little room. */
  save?: boolean;
}) {
  const { given } = useFileLinks();
  if (!url && !b64) return null;
  if (!url) {
    const type = mime ?? 'image/png';
    const save = () => saveFile(new Blob([Uint8Array.from(atob(b64!), c => c.charCodeAt(0))], { type }), withExtension(name, type));
    return (
      <div className="row-actions result-links">
        <button type="button" className={LOOK} data-testid={`${testid}-download`} onClick={save}>Download</button>
      </div>
    );
  }
  const open = !saveOnly && !isFileRoute(url);
  return (
    <div className="row-actions result-links">
      {open && <FileLink opens url={url} name={name} className={LOOK} testid={`${testid}-open`}>Open</FileLink>}
      <FileLink url={url} name={name} place={place} className={LOOK} testid={`${testid}-download`}>Download</FileLink>
      {open && <CopyButton small text={given(url)} what={until ? `the link, which works until ${whenText(until)}` : 'the link'} label="Copy link" testid={`${testid}-copy`} />}
    </div>
  );
}
