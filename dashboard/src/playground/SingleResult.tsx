import type { ImageResult, SegmentationMask } from '@litegen/sdk';
import CopyButton from '../components/CopyButton';
import Elapsed from '../components/Elapsed';
import ModelPreview from '../components/ModelPreview';
import PackageDownloads from '../components/PackageDownloads';
import Picture from '../components/Picture';
import ResultLinks from '../components/ResultLinks';
import Tabs from '../components/Tabs';
import VideoResult from '../components/VideoResult';
import { curl } from '../components/code-samples';
import { validAssets } from '../components/model3d-assets';
import { fileNameOf } from '../components/result-file';
import { tookText } from '../dates';
import { useApiAddress } from '../hooks/useApiAddress';
import { formatCost } from '../money';
import { ENDPOINT, cancelledText, type Answer, type RunKind } from './run';

/** A run, under way or finished, just made or from history. */
export interface Shown {
  kind: RunKind;
  request: Record<string, unknown>;
  answer: Answer | null;
  /** How long it took, in milliseconds. */
  tookMs?: number;
  /** What the server dropped, strict mode being off, instead of refusing the request. */
  dropped: string[];
  /** Its person cancelled it. */
  cancelled?: boolean;
}

export type ResultTab = 'image' | 'request' | 'response';

const RESULT: Record<RunKind, [tab: string, thing: string]> = {
  image: ['Image', 'image'],
  segment: ['Masks', 'masks'],
  video: ['Video', 'clip'],
  model3d: ['3D Model', 'mesh'],
};

/** What one run sent, what it was answered, and what it made. */
export default function SingleResult({ shown, kind, busy, progress, tab, onTab }: {
  shown: Shown | null;
  /** What the chosen model makes, before anything was made. */
  kind: RunKind;
  busy: boolean;
  /** How far a job is, in percent; null when nobody says. */
  progress: number | null;
  tab: ResultTab;
  onTab: (tab: ResultTab) => void;
}) {
  const address = useApiAddress();
  const [title, thing] = RESULT[shown?.kind ?? kind];
  const cost = (shown?.answer?.usage as { cost_usd?: number } | null | undefined)?.cost_usd;
  const said = shown?.answer ? [cost != null && formatCost(cost), shown.tookMs != null && tookText(shown.tookMs)].filter(Boolean).join(' · ') : '';
  const waiting = progress !== null ? `generating… ${progress}%` : busy ? 'generating…' : shown?.cancelled ? cancelledText(shown.kind) : `No ${thing} yet`;
  return (
    <>
      <Tabs label="Result" testid="playground-tab" value={tab} onChange={onTab}
        tabs={[{ value: 'image', label: title }, { value: 'request', label: 'Request JSON' }, { value: 'response', label: 'Response JSON' }]} />
      {shown && shown.dropped.length > 0 && (
        <p className="note-warn" data-testid="playground-dropped">Not supported by this model, so dropped (strict mode was off): <code>{shown.dropped.join(', ')}</code></p>
      )}
      {tab === 'image' && (
        <div className="playground-image-area" aria-live="polite">
          {shown?.answer ? <Output kind={shown.kind} answer={shown.answer} /> : <span className="mg-muted">{waiting}{busy && <Elapsed />}</span>}
        </div>
      )}
      {tab === 'image' && said && <p className="mg-muted large-result-said" data-testid="playground-said">{said}</p>}
      {tab === 'request' && (
        <>
          <pre className="code-box" data-testid="playground-request-json">{shown ? JSON.stringify(shown.request, null, 2) : '// No request yet'}</pre>
          {shown && (
            <div className="row-actions result-links">
              <CopyButton small text={curl({ address, route: ENDPOINT[shown.kind], body: shown.request })} what="the curl command" label="Copy as curl" testid="playground-copy-curl" />
            </div>
          )}
        </>
      )}
      {tab === 'response' && <pre className="code-box" data-testid="playground-response-json">{shown?.answer ? JSON.stringify(shown.answer, null, 2) : '// No response yet'}</pre>}
    </>
  );
}

function Output({ kind, answer }: { kind: RunKind; answer: Answer }) {
  const { id, model } = answer as { id?: string; model?: string };
  /** The answer's `index`th file, as it is opened, saved and linked to. */
  const fileAt = (index: number, url?: string | null, until?: string | null) => ({ url, until, name: fileNameOf({ model: model ?? '', id, url, index }), place: id ? { generationId: id, index } : undefined });
  if (kind === 'model3d') {
    // An answer from history comes from this browser's storage: checked, not trusted.
    const assets = validAssets(answer.assets);
    // One result has all the attention, so it gets the inspector; Compare's tiles stay compact.
    return <div className="playground-3d"><ModelPreview assets={assets} testId="playground-mesh" /><PackageDownloads assets={assets} testId="playground-packages" /></div>;
  }
  if (kind === 'video') {
    const url = String(answer.video_url);
    return <figure><VideoResult key={url} url={url} testId="playground-video" autoPlay /><ResultLinks file={fileAt(0, url, answer.video_url_expires_at as string | undefined)} testid="playground-video" /></figure>;
  }
  if (kind === 'segment') return <Masks masks={answer.masks as Mask[]} nameOf={index => fileAt(index).name} />;
  const made = answer.data as ImageResult[] | undefined;
  if (!made?.length) return <span className="mg-muted">The answer holds no image.</span>;
  // A multiview answer holds one a side.
  return made.map((image, i) => {
    const testid = i === 0 ? 'playground-image' : `playground-image-${i}`;
    const side = image.view ? `${image.view}${image.yaw_deg != null ? `, ${image.yaw_deg}°` : ''}` : '';
    return (
      <figure key={i}>
        <Picture url={image.url} b64={image.b64_json} mime={image.content_type} testid={testid} alt={side ? `Generated, ${side}` : 'Generated'} />
        {side && <figcaption className="mg-muted mg-small">{side}</figcaption>}
        <ResultLinks file={{ ...fileAt(i, image.url, image.expires_at), b64: image.b64_json, mime: image.content_type }} testid={testid} />
      </figure>
    );
  });
}

/** A mask, whose image is left out of history. */
type Mask = Omit<SegmentationMask, 'png_base64'> & Partial<Pick<SegmentationMask, 'png_base64'>>;

function Masks({ masks, nameOf }: { masks: Mask[]; nameOf: (index: number) => string }) {
  if (!masks.length) return <span className="mg-muted">Nothing was found to select.</span>;
  return (
    <ul className="pg-masks" data-testid="playground-masks">
      {masks.map((m, i) => (
        <li key={i} data-testid={`playground-mask-${i}`}>
          {m.png_base64 ? <img src={`data:image/png;base64,${m.png_base64}`} alt={`Mask ${i + 1}`} /> : <span className="pg-structured-note">mask image not kept in history</span>}
          {/* litegen keeps no masks: who wants one saves it. */}
          <ResultLinks file={{ b64: m.png_base64, name: nameOf(i) }} testid={`playground-mask-${i}`} />
          <span>{m.score != null ? `score ${m.score.toFixed(2)} · ` : ''}box {m.box.x},{m.box.y} {m.box.w}×{m.box.h}</span>
        </li>
      ))}
    </ul>
  );
}
