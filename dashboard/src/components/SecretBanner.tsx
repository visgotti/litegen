import { useIntoView } from '../hooks/useIntoView';
import { useModels } from '../hooks/useModels';
import CodeSamples from './CodeSamples';
import CopyButton from './CopyButton';

/**
 * An API key's secret, new or rotated: shown once, since the server never
 * shows it again, so it comes into view. With it, what to do with it now.
 */
export default function SecretBanner({ secret, publicId, rotated, scopes = '', variables }: {
  secret: string;
  publicId?: string | null;
  rotated?: boolean;
  /** What the key may do, as the API lists it. */
  scopes?: string;
  /** The environment variables a tool's setup reads it from. */
  variables?: readonly string[];
}) {
  const ref = useIntoView<HTMLDivElement>(secret);
  const line = variables && `export ${variables.map(name => `${name}=${secret}`).join(' ')}`;
  return (
    <>
      <div ref={ref} className="alert alert-success" data-testid={rotated ? 'key-rotate-result-banner' : 'key-created-banner'}>
        {rotated && <div>The key was rotated: its old secret no longer works.</div>}
        {publicId && <div>Public key id: <code data-testid="key-public-id" className="select-all">{publicId}</code></div>}
        <div className="row-actions">
          <span>Secret key: <code data-testid="key-secret" className="select-all">{secret}</code></span>
          <CopyButton small text={secret} what="the secret" testid="key-secret-copy" />
        </div>
        {line && (
          <div className="row-actions">
            <span>For the setups above, in the shell that starts the tool: <code data-testid="key-export" className="select-all">{line}</code></span>
            <CopyButton small text={line} what="the line" testid="key-export-copy" />
          </div>
        )}
        <small>Copy the secret now: it won&apos;t be shown again.</small>
      </div>
      {!line && scopes.split(',').some(s => s.trim() === 'generate') && <FirstRequest apiKey={secret} />}
    </>
  );
}

/** A request that works as it stands, for whoever has just made the key. It holds the secret, and goes with it. */
function FirstRequest({ apiKey }: { apiKey: string }) {
  const models = useModels();
  return (
    <section className="card">
      <h3 className="card-title">Try the new key</h3>
      <CodeSamples models={models} apiKey={apiKey} />
    </section>
  );
}
