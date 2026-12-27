import { useState, type FormEvent } from 'react';
import { Link } from 'react-router-dom';
import type { ConnectedApp } from '@litegen/sdk';
import { publicAddress } from '../api-address';
import AddressNotice from '../components/AddressNotice';
import CodeSamples from '../components/CodeSamples';
import CopyButton from '../components/CopyButton';
import ErrorBanner from '../components/ErrorBanner';
import SecretBanner from '../components/SecretBanner';
import Tabs from '../components/Tabs';
import { useConfirm } from '../components/confirm';
import { useCan } from '../components/useCan';
import { useTenant } from '../context/tenant';
import { useAction } from '../hooks/useAction';
import { useApiAddress } from '../hooks/useApiAddress';
import { useLoad } from '../hooks/useLoad';
import { useModels } from '../hooks/useModels';
import { client } from '../sdk-client';
import { CLIENTS, cursorInstallLink, keyVariables, presetFits, snippets, vscodeInstallLink, type ClientId, type McpUrls } from './connect-snippets';
import { PRESETS, availablePresets, type ScopePreset } from './key-scopes';
import './connect.css';

/** The MCP setup guides, one page per client. */
const DOCS_URL = 'https://github.com/visgotti/litegen/tree/main/docs/mcp';
const FITS = { ai: 'For /mcp', admin: 'For /admin/mcp', both: 'For both endpoints' } as const;
/** A server entry that reads the key from LITEGEN_API_KEY, for install links. */
const ENV_KEY = { Authorization: 'Bearer ${env:LITEGEN_API_KEY}' };

type NamedPreset = Exclude<ScopePreset, 'custom'>;

/** The clients that call the server from their maker's own computers, wherever the person using them is. */
const CALLS_FROM_OUTSIDE: Partial<Record<ClientId, string>> = { claude: 'Claude', chatgpt: 'ChatGPT' };

/** Call LiteGen from code, and from AI tools: the addresses, code to copy, each MCP client's setup, a key for it, and the apps connected through OAuth. */
export default function Connect() {
  const can = useCan();
  const { who } = useTenant();
  const config = useLoad('config', signal => client.auth.config(signal));
  // Null when the server has MCP turned off.
  const mcp = config.data && (config.data.mcp ?? null);
  const urls: McpUrls | null = mcp ? { ai: mcp.ai_url, ...(mcp.admin_url ? { management: mcp.admin_url } : {}) } : null;

  return (
    <div>
      <h2 className="page-title">Connect</h2>
      <AddressNotice />
      {can('generation:create') && <FromCode />}

      <h2 className="page-title connect-tools">AI tools</h2>
      <p className="connect-intro">
        Use LiteGen from Claude, ChatGPT, Cursor, VS Code, Codex and any other MCP client: generate images, video and 3D
        models, and manage keys, budgets and spend, with the same permissions as the API.{' '}
        <a href={DOCS_URL} target="_blank" rel="noreferrer">Setup guides</a>
      </p>

      <ErrorBanner error={config.error} testid="connect-error" onRetry={config.reload} />
      {config.loading && <div className="loading">Loading…</div>}
      {mcp === null && (
        <div className="alert alert-error" data-testid="connect-mcp-off">
          MCP is turned off on this server (<code>mcp.enabled: false</code> in its configuration).
        </div>
      )}

      {urls && (
        <>
          <section className="connect-section">
            <h3>Endpoints</h3>
            <p>
              {mcp?.oauth
                ? 'Clients connect with an API key, or sign in with your LiteGen account (OAuth).'
                : 'Clients connect with an API key. OAuth sign-in is turned off on this server.'}
            </p>
            <Endpoint label="AI" url={urls.ai} testid="connect-ai-url" what="the AI endpoint" />
            {urls.management && <Endpoint label="Management" url={urls.management} testid="connect-admin-url" what="the management endpoint" />}
          </section>
          <ClientSetup urls={urls} />
          {/* A key is made by whoever may write their own. */}
          {(can('key:write:any') || can('key:write:own')) && <NewMcpKey canGrantAdmin={can('key:write:any')} />}
        </>
      )}

      <section className="connect-section">
        <h3>Connected apps</h3>
        <p>Apps you signed in to LiteGen with OAuth. Revoking one stops its access at once.</p>
        {who?.kind === 'person' ? <ConnectedApps /> : <p className="connect-small">Sign in with your account to see the apps you have connected.</p>}
      </section>
    </div>
  );
}

/** Where the API is, and a request to it. */
function FromCode() {
  const address = useApiAddress();
  const models = useModels();
  return (
    <section className="connect-section">
      <h3>From your code</h3>
      <p>
        Your apps call this address, each with <Link className="text-link" to="/keys">a key of its own</Link>. The code reads the key from <code>LITEGEN_API_KEY</code>.
      </p>
      <Endpoint label="API" url={address} testid="connect-api-url" what="the address" />
      <CodeSamples models={models} />
    </section>
  );
}

function Endpoint({ label, url, testid, what }: { label: string; url: string; testid: string; what: string }) {
  return (
    <div className="connect-url">
      <span className="connect-url-label">{label}</span>
      <code data-testid={testid}>{url}</code>
      <CopyButton text={url} what={what} />
    </div>
  );
}

function ClientSetup({ urls }: { urls: McpUrls }) {
  const [tab, setTab] = useState<ClientId>('claude-code');
  const caller = CALLS_FROM_OUTSIDE[tab];
  return (
    <section className="connect-section">
      <h3>Set up a client</h3>
      <p>Key-based setups read the key from <code>LITEGEN_API_KEY</code>: create one below and set it in your environment.</p>
      <Tabs pills label="Client" testid="connect-tab" tabs={CLIENTS.map(c => ({ value: c.id, label: c.label }))} value={tab} onChange={setTab} />
      {caller && !publicAddress(urls.ai) && (
        <p className="notice notice-warn page-notice" data-testid="connect-not-public">
          {caller} can’t reach {urls.ai}: it calls from its maker’s own servers, so this gateway needs a public address with HTTPS first.{' '}
          <a href={`${DOCS_URL}/self-hosting.md#oauth`} target="_blank" rel="noreferrer">What that takes</a>
        </p>
      )}
      {tab === 'cursor' && (
        <div className="connect-install">
          <a className="btn btn-secondary" data-testid="connect-install-cursor" href={cursorInstallLink('litegen', { url: urls.ai, headers: ENV_KEY })}>
            Add to Cursor
          </a>
        </div>
      )}
      {tab === 'vscode' && (
        <div className="connect-install">
          <a className="btn btn-secondary" data-testid="connect-install-vscode" href={vscodeInstallLink('litegen', { type: 'http', url: urls.ai, headers: ENV_KEY })}>
            Install in VS Code
          </a>
        </div>
      )}
      <div data-testid="connect-snippets">
        {snippets(urls, tab).map(s => (
          <div className="connect-snippet" key={s.label}>
            <div className="connect-snippet-head">
              <span>{s.label}</span>
              {s.language !== 'text' && <CopyButton text={s.code} what="the snippet" />}
            </div>
            <pre><code>{s.code}</code></pre>
          </div>
        ))}
      </div>
    </section>
  );
}

function NewMcpKey({ canGrantAdmin }: { canGrantAdmin: boolean }) {
  const presets = availablePresets(canGrantAdmin).filter((p): p is NamedPreset => p !== 'custom');
  const [preset, setPreset] = useState<NamedPreset>('ai');
  const [name, setName] = useState('MCP');
  const [made, setMade] = useState<{ secret: string; publicId: string; variables: string[] } | null>(null);
  const make = useAction();

  const submit = (e: FormEvent) => {
    e.preventDefault();
    void make.run(async () => {
      const key = await client.keys.create({ name: name.trim() || 'MCP', scopes: PRESETS[preset].scopes });
      setMade({ secret: key.key, publicId: key.public_id, variables: keyVariables(preset) });
    });
  };

  return (
    <section className="connect-section">
      <h3>Create a key for MCP</h3>
      <p>Pick what the client may do. The key is shown once.</p>
      <form onSubmit={submit}>
        <div className="connect-presets">
          {presets.map(p => (
            <label className="connect-preset" key={p}>
              <input type="radio" name="connect-preset" data-testid={`connect-preset-${p}`} checked={preset === p} onChange={() => setPreset(p)} />
              <span className="connect-preset-text">
                <strong>{PRESETS[p].label}</strong>
                <span>{FITS[presetFits(p)]}</span>
                <span>{PRESETS[p].description}</span>
              </span>
            </label>
          ))}
        </div>
        <div className="connect-key-form">
          <input className="input" data-testid="connect-key-name" value={name} onChange={e => setName(e.target.value)} aria-label="Key name" />
          <button type="submit" className="btn btn-primary" data-testid="connect-create-key" disabled={make.busy}>Create key</button>
        </div>
      </form>
      <ErrorBanner error={make.error} testid="connect-key-error" />
      {made && <SecretBanner {...made} />}
    </section>
  );
}

function ConnectedApps() {
  const apps = useLoad('grants', signal => client.oauth.listGrants({}, signal));
  const change = useAction();
  const confirm = useConfirm();

  const revoke = async (app: ConnectedApp) => {
    const yes = await confirm({
      title: `Revoke the access of ${app.client_name}?`,
      body: 'It is shut out at once. To use LiteGen from it again, you sign in there again.',
      action: 'Revoke access',
    });
    if (yes && await change.run(() => client.oauth.revokeGrant(app.id), { done: `Disconnected ${app.client_name}` })) apps.reload();
  };

  return (
    <>
      <ErrorBanner error={apps.error} testid="connected-apps-error" onRetry={apps.reload} />
      <ErrorBanner error={change.error} testid="connected-app-error" />
      {apps.loading && <div className="mg-muted">Loading…</div>}
      {apps.data?.length === 0 && <p className="connect-small" data-testid="connected-apps-empty">No apps connected yet.</p>}
      {apps.data && apps.data.length > 0 && (
        <div className="table-container">
          <table>
            <thead><tr><th>App</th><th>Endpoint</th><th>Scopes</th><th>Last used</th><th aria-label="Actions" /></tr></thead>
            <tbody>
              {apps.data.map(app => (
                <tr key={app.id} data-testid="connected-app-row">
                  <td>{app.client_name}</td>
                  <td>{app.surface === 'admin' ? '/admin/mcp' : '/mcp'}</td>
                  <td>{app.scopes.join(' ')}</td>
                  <td>{app.last_used_at ? new Date(app.last_used_at).toLocaleString() : 'Never'}</td>
                  <td>
                    <button type="button" className="btn btn-danger btn-small" disabled={change.busy} onClick={() => void revoke(app)}>Revoke</button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}
