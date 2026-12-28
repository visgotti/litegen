import { useState, type ReactNode } from 'react';
import { datedName, saveFile } from '../download';
import { useAction } from '../hooks/useAction';
import type { Live } from '../hooks/useLive';
import ErrorBanner from './ErrorBanner';
import PageHead from './PageHead';

/** The head of a page that is a list: read it again, now or every few seconds, and take it along as a file. */
export default function ListHead({ testid, about, onRefresh, live, csv, children }: {
  testid: string;
  /** What the list is, in a sentence. */
  about?: ReactNode;
  onRefresh?: () => void;
  live?: Live;
  /** What the page shows, as a file; `left` says what of it the file has no room for. */
  csv?: () => Promise<{ blob: Blob; left: string }>;
  /** More controls, before these. */
  children?: ReactNode;
}) {
  const save = useAction();
  const [left, setLeft] = useState('');
  const run = () => save.run(async () => {
    setLeft('');
    const file = await csv!();
    saveFile(file.blob, datedName(testid));
    setLeft(file.left);
  });
  return (
    <>
      <PageHead about={about}>
        {children}
        {live && (
          <label className="toggle-row" title="Read again every 5 seconds, while this page is in view">
            <input type="checkbox" data-testid={`${testid}-live`} checked={live.on} onChange={e => live.set(e.target.checked)} />
            Live
          </label>
        )}
        {onRefresh && <button type="button" className="btn" data-testid={`${testid}-refresh`} onClick={onRefresh}>Refresh</button>}
        {csv && <button type="button" className="btn" data-testid={`${testid}-export-csv`} disabled={save.busy} onClick={() => void run()}>{save.busy ? 'Exporting…' : 'Export CSV'}</button>}
      </PageHead>
      <ErrorBanner error={save.error} testid={`${testid}-export-error`} />
      {left && <p className="note-warn" data-testid={`${testid}-export-cut`}>{left}</p>}
    </>
  );
}
