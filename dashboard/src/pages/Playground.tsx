import { useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import ErrorBanner from '../components/ErrorBanner';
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
import { client } from '../sdk-client';

const MODES = [{ value: 'single', label: 'Single' }, { value: 'compare', label: 'Compare' }] as const;

/** Making things by hand: with one model and all it takes, or one prompt over several. */
export default function Playground() {
  const { get, put } = useInAddress();
  const [mode, setMode] = useState<'single' | 'compare'>('single');
  const { data, error, reload } = useModels();
  const models = useMemo(() => offered(data ?? []), [data]);

  // A logged request to make again, or to change: `?request=` names it.
  const asked = get('request');
  const stored = useLoad(asked || null, async signal => storedRequest(...await Promise.all([
    client.logs.get(asked, signal), orNull(client.generations.get(asked, signal)), orNull(client.logs.getArtifact(asked, signal)),
  ])));
  // One of a Compare run, taken on in Single mode.
  const [taken, setTaken] = useState<Start>();
  const start = taken ?? stored.data;

  // Of both modes: what was typed for one model is what to compare others by.
  const [typed, setPrompt] = useState<string>();
  const both = { models, prompt: typed ?? String(start?.body.prompt ?? ''), onPrompt: setPrompt };

  const goOn = (from: Start) => {
    put({ model: String(from.body.model) });
    setPrompt(String(from.body.prompt ?? ''));
    setTaken(from);
    setMode('single');
  };

  return (
    <div>
      <h2 className="page-title">Playground</h2>
      <Tabs pills label="Mode" testid="pg-mode" tabs={MODES} value={mode} onChange={to => { setTaken(undefined); setMode(to); }} />
      <ErrorBanner error={error} testid="playground-models-error" onRetry={reload} />
      {data?.length === 0 && (
        <p className="mg-hint" data-testid="playground-no-models">No model may be used here: what the organization, its application or your budget allows leaves none.</p>
      )}
      {data && data.length > 0 && !data.some(m => m.is_available) && <NoneUsable onChange={reload} />}
      <ErrorBanner error={stored.error} testid="playground-request-error" onRetry={stored.reload} />
      {stored.data && (
        <p className="mg-hint" data-testid="playground-request">
          As it was asked for in <Link className="text-link" to={`/logs?log=${encodeURIComponent(asked)}`}>{asked}</Link>.
          {stored.data.lost > 0 && ` It went with ${stored.data.lost === 1 ? 'an image' : `${stored.data.lost} images`} litegen didn’t keep: add ${stored.data.lost === 1 ? 'it' : 'them'} again before you generate.`}
        </p>
      )}
      {stored.loading ? <div className="loading">Loading the request…</div>
        : mode === 'single' ? <SingleMode key={asked} {...both} start={start} /> : <CompareMode {...both} onGoOn={goOn} />}
    </div>
  );
}
