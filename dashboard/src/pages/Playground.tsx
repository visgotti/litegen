import { useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import ErrorBanner from '../components/ErrorBanner';
import PageHead from '../components/PageHead';
import Tabs from '../components/Tabs';
import { orNull } from '../components/limits';
import { offered } from '../components/model-list';
import { useInAddress } from '../hooks/useInAddress';
import { useLoad } from '../hooks/useLoad';
import { useModels } from '../hooks/useModels';
import CompareMode from '../playground/CompareMode';
import NoneUsable from '../playground/NoneUsable';
import SingleMode from '../playground/SingleMode';
import { storedRequest } from '../playground/stored-request';
import type { Start } from '../playground/types';
import { useComparison } from '../playground/useComparison';
import { FormsUploads } from '../playground/useUploads';
import { readRequest } from '../reads';
import { client } from '../sdk-client';

const MODES = [{ value: 'single', label: 'Single' }, { value: 'compare', label: 'Compare' }] as const;

/** Making things by hand: with one model and all it takes, or one prompt over several. */
export default function Playground() {
  const { get, go } = useInAddress();
  // Each a step, so that the way back from a result that was taken on in Single mode is to the comparison it is of.
  const mode = get('mode') === 'compare' ? 'compare' : 'single';
  const comparison = useComparison();
  const { data, error, reload } = useModels();
  const models = useMemo(() => offered(data ?? []), [data]);

  // A logged request to make again, or to change: `?request=` names it.
  const asked = get('request');
  const stored = useLoad(asked || null, async signal => storedRequest(...await Promise.all([
    readRequest(asked, false, signal), orNull(client.generations.get(asked, signal)), orNull(client.logs.getArtifact(asked, signal)),
  ])));
  // One of a Compare run, taken on in Single mode.
  const [taken, setTaken] = useState<Start>();
  const start = taken ?? stored.data;

  // Of both modes: what was typed for one model is what to compare others by.
  const [typed, setPrompt] = useState<string>();
  const both = { models, prompt: typed ?? String(start?.body.prompt ?? ''), onPrompt: setPrompt };

  const goOn = (from: Start) => {
    setPrompt(String(from.body.prompt ?? ''));
    setTaken(from);
    go({ mode: '', model: String(from.body.model) });
  };

  return (
    <div>
      <PageHead><Tabs pills label="Mode" testid="pg-mode" tabs={MODES} value={mode} onChange={to => { setTaken(undefined); go({ mode: to === 'single' ? '' : to }); }} /></PageHead>
      <ErrorBanner error={error} testid="playground-models-error" onRetry={reload} />
      {data?.length === 0 && (
        <p className="hint" data-testid="playground-no-models">No model may be used here: what the organization, its application or your budget allows leaves none.</p>
      )}
      {data && data.length > 0 && !data.some(m => m.is_available) && <NoneUsable onChange={reload} />}
      <ErrorBanner error={stored.error} testid="playground-request-error" onRetry={stored.reload} />
      {stored.data && (
        <p className="hint" data-testid="playground-request">
          As it was asked for in <Link to={`/logs?log=${encodeURIComponent(asked)}`}>{asked}</Link>.
          {stored.data.lost > 0 && ` It went with ${stored.data.lost === 1 ? 'an image' : `${stored.data.lost} images`} LiteGen didn’t keep: add ${stored.data.lost === 1 ? 'it' : 'them'} again before you generate.`}
        </p>
      )}
      {stored.loading ? <div className="loading">Loading the request…</div>
        : mode === 'single' ? <SingleMode key={asked} {...both} start={start} />
          : <FormsUploads value={comparison.uploads}><CompareMode {...both} held={comparison} onGoOn={goOn} /></FormsUploads>}
    </div>
  );
}
