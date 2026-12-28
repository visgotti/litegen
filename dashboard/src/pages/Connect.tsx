import { Fragment, useState, type FormEvent } from 'react';
import { Link } from 'react-router-dom';
import type { ConnectedApp } from '@litegen/sdk';
import { publicAddress } from '../api-address';
import AddressNotice from '../components/AddressNotice';
import Card from '../components/Card';
import CodeSamples from '../components/CodeSamples';
import CopyButton from '../components/CopyButton';
import ErrorBanner from '../components/ErrorBanner';
import Field from '../components/Field';
import PageHead from '../components/PageHead';
import SecretBanner from '../components/SecretBanner';
import Table from '../components/Table';
import Tabs from '../components/Tabs';
import When from '../components/When';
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
  // A key is made by whoever may write their own.
  const mayMake = can('key:write:any') || can('key:write:own');
  const config = useLoad('config', signal => client.auth.config(signal));
  // Null when the server has MCP turned off.
  const mcp = config.data && (config.data.mcp ?? null);
  const urls: McpUrls | null = mcp ? { ai: mcp.ai_url, ...(mcp.admin_url ? { management: mcp.admin_url } : {}) } : null;

  return (
    <div>
      <PageHead about={<>
        From your own code, or from Claude, ChatGPT, Cursor, VS Code, Codex and any other AI tool that speaks MCP: they make images, video and 3D
        models, and manage keys, budgets and spend, with the same permissions as the API. <a href={DOCS_URL} target="_blank" rel="noreferrer">Setup guides</a>
      </>} />
      <AddressNotice />
      {can('generation:create') && <FromCode mayMake={mayMake} />}

      <ErrorBanner error={config.error} testid="connect-error" onRetry={config.reload} />
      {config.loading && <div className="loading">Loading…</div>}
      {mcp === null && (
        <p className="notice" data-testid="connect-mcp-off">AI tools can’t connect: MCP is turned off on this gateway (<code>mcp.enabled: false</code> in its configuration).</p>
      )}

      {urls && (
        <>
          <Card title="AI tools" about={mcp?.oauth
            ? 'They connect with an API key, or sign in with your LiteGen account (OAuth).'
            : 'They connect with an API key. OAuth sign-in is turned off on this gateway.'}>
            <Endpoint label="AI" url={urls.ai} testid="connect-ai-url" what="the AI endpoint" />
            {urls.management && <Endpoint label="Management" url={urls.management} testid="connect-admin-url" what="the management endpoint" />}
          </Card>
          <ClientSetup urls={urls} mayMake={mayMake} />
          {mayMake && <NewMcpKey canGrantAdmin={can('key:write:any')} />}
        </>
      )}

      <Card title="Connected apps" about="The apps you signed in to LiteGen from (OAuth). One whose access you revoke is shut out at once.">
        {who?.kind === 'person' ? <ConnectedApps /> : <p className="muted">Sign in with your account to see the apps you have connected.</p>}
      </Card>
    </div>
  );
}

/** Where the API is, and a request to it. */
function FromCode({ mayMake }: { mayMake: boolean }) {
  const address = useApiAddress();
  const models = useModels();
  return (
    <Card title="Your code" about={<>Your apps call this address, each with {mayMake ? <Link to="/keys">a key of its own</Link> : 'a key of its own'}. The code reads the key from <code>LITEGEN_API_KEY</code>.</>}>
      <Endpoint label="API" url={address} testid="connect-api-url" what="the address" />
      <CodeSamples models={models} />
    </Card>
  );
}

function Endpoint({ label, url, testid, what }: { label: string; url: string; testid: string; what: string }) {
  return (
    <div className="address">
      <span>{label}</span>
      <code data-testid={testid}>{url}</code>
      <CopyButton text={url} what={what} />
    </div>
  );
}

function ClientSetup({ urls, mayMake }: { urls: McpUrls; mayMake: boolean }) {
  const [tab, setTab] = useState<ClientId>('claude-code');
  const caller = CALLS_FROM_OUTSIDE[tab];
  return (
    <Card title="Set up an AI tool" about={<>Those set up with a key read it from <span data-testid="connect-key-from"><code>LITEGEN_API_KEY</code>: {mayMake ? 'create one below and set it in your environment.' : 'ask an owner or admin for one, and set it in your environment.'}</span></>}>
      <Tabs pills label="Client" testid="connect-tab" tabs={CLIENTS.map(c => ({ value: c.id, label: c.label }))} value={tab} onChange={setTab} />
      {caller && !publicAddress(urls.ai) && (
        <p className="notice notice-warn" data-testid="connect-not-public">
          {caller} can’t reach {urls.ai}: it calls from its maker’s own servers, so this gateway needs a public address with HTTPS first.{' '}
          <a href={`${DOCS_URL}/self-hosting.md#oauth`} target="_blank" rel="noreferrer">What that takes</a>
        </p>
      )}
      {tab === 'cursor' && <Install testid="connect-install-cursor" href={cursorInstallLink('litegen', { url: urls.ai, headers: ENV_KEY })}>Add to Cursor</Install>}
      {tab === 'vscode' && <Install testid="connect-install-vscode" href={vscodeInstallLink('litegen', { type: 'http', url: urls.ai, headers: ENV_KEY })}>Install in VS Code</Install>}
      <div data-testid="connect-snippets">
        {snippets(urls, tab).map(s => (
          <Fragment key={s.label}>
            <div className="code-head">
              <span>{s.label}</span>
              {s.language !== 'text' && <CopyButton small text={s.code} what="the snippet" />}
            </div>
            <pre className={s.language === 'text' ? 'code-box prose' : 'code-box lines'}><code>{s.code}</code></pre>
          </Fragment>
        ))}
      </div>
    </Card>
  );
}

function Install({ testid, href, children }: { testid: string; href: string; children: string }) {
  return <p className="hint"><a className="btn" data-testid={testid} href={href}>{children}</a></p>;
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
    <Card title="A key for AI tools" about="Pick what the tool may do. The key is shown once.">
      <form onSubmit={submit}>
        <div className="choices">
          {presets.map(p => (
            <label className="choice" key={p}>
              <input type="radio" name="connect-preset" data-testid={`connect-preset-${p}`} checked={preset === p} onChange={() => setPreset(p)} />
              <span>
                <strong>{PRESETS[p].label}</strong>
                <span>{FITS[presetFits(p)]}</span>
                <span>{PRESETS[p].description}</span>
              </span>
            </label>
          ))}
        </div>
        <div className="form-row form-actions">
          <Field label="Name"><input className="input" data-testid="connect-key-name" value={name} onChange={e => setName(e.target.value)} /></Field>
          <button type="submit" className="btn btn-primary" data-testid="connect-create-key" disabled={make.busy}>Create key</button>
        </div>
      </form>
      <ErrorBanner error={make.error} testid="connect-key-error" />
      {made && <SecretBanner {...made} />}
    </Card>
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
    if (yes && await change.run(() => client.oauth.revokeGrant(app.id), { done: `Access of ${app.client_name} revoked` })) apps.reload();
  };

  return (
    <>
      <ErrorBanner error={apps.error} testid="connected-apps-error" onRetry={apps.reload} />
      <ErrorBanner error={change.error} testid="connected-app-error" />
      {apps.loading && <div className="muted">Loading…</div>}
      {apps.data && (
        <Table stacks rows={apps.data} idOf={app => app.id} rowTestid={() => 'connected-app-row'} emptyTestid="connected-apps-empty" empty="No apps connected yet. One is here once you have signed in from it."
          columns={[
            { head: 'App', cell: app => app.client_name },
            { head: 'Endpoint', cell: app => <code>{app.surface === 'admin' ? '/admin/mcp' : '/mcp'}</code> },
            { head: 'Scopes', cell: app => <code>{app.scopes.join(' ')}</code> },
            { head: 'Last used', cell: app => (app.last_used_at ? <When at={app.last_used_at} as="ago" /> : <span className="muted">never</span>) },
            { head: 'Actions', acts: true, cell: app => <button type="button" className="btn btn-danger btn-small" disabled={change.busy} onClick={() => void revoke(app)}>Revoke</button> },
          ]} />
      )}
    </>
  );
}
