import type { FormEvent } from 'react';
import type { AppAccessSettings } from '@litegen/sdk';
import { useAction } from '../hooks/useAction';
import { useFilled } from '../hooks/useFilled';
import { useLoad, type Loaded } from '../hooks/useLoad';
import { client } from '../sdk-client';
import AccessFields from './AccessFields';
import Card from './Card';
import ErrorBanner from './ErrorBanner';
import When from './When';
import { accessBody, accessFormOf, describeAccess } from './access';
import { useConfirm } from './confirm';
import { useCan } from './useCan';

/** Who may open an application's stored files, and for how long they are kept. */
export default function AppAccessCard({ appId, name }: { appId: string; name: string }) {
  const canEdit = useCan()('storage_cred:write');
  const access = useLoad('access', signal => client.apps.access.get(appId, signal));
  const a = access.data;
  return (
    <Card title="Access to stored files" testid="access-card" about={<>
      How the links to {name}’s images, videos and 3D files work, and who may open them. A field left on default follows
      the gateway’s setting.
    </>}>
      {access.loading && <div className="muted">Loading…</div>}
      {!a && <ErrorBanner error={access.error} testid="access-error" onRetry={access.reload} />}
      {a && <p data-testid="access-effective" className="hint">In force: {describeAccess(a.effective)}</p>}
      {a && canEdit && <AccessForm appId={appId} name={name} access={access} stored={a} />}
    </Card>
  );
}

function AccessForm({ appId, name, access, stored }: { appId: string; name: string; access: Loaded<AppAccessSettings>; stored: AppAccessSettings }) {
  const { form, setForm, save: saveForm } = useFilled(() => accessFormOf(stored.overrides));
  const change = useAction();
  const confirm = useConfirm();

  const save = (e: FormEvent) => {
    e.preventDefault();
    const { body, error } = accessBody(form);
    if (!body) return change.setError(error ?? '');
    const shown = (now: AppAccessSettings) => {
      access.setData(now);
      return accessFormOf(now.overrides);
    };
    void change.run(() => saveForm(
      async () => shown(await client.apps.access.get(appId)),
      async () => shown(await client.apps.access.put(appId, body)),
    ), { done: 'Access settings saved' });
  };

  const revoke = async () => {
    const yes = await confirm({
      title: `Revoke every link to ${name}’s files?`,
      body: 'Every link LiteGen signed for them until now stops working, wherever it was sent. A bucket’s own links work until they expire. The files stay, and new links work.',
      action: 'Revoke links',
    });
    if (yes) void change.run(async () => {
      await client.apps.access.revokeLinks(appId);
      access.reload();
    }, { done: 'Links revoked' });
  };

  return (
    <form className="form-stack form-narrow" onSubmit={save}>
      <AccessFields tid="access" form={form} onChange={setForm} fallback="Gateway default" whose="this application" />
      {stored.effective.mode !== 'public' && (
        <p data-testid="access-bucket-note" className="note-warn">
          Signed and private links protect nothing while the bucket itself is public: keep the bucket private (S3 Block Public Access).
        </p>
      )}
      <ErrorBanner error={change.error} testid="access-error" />
      <div className="row-actions">
        <button type="submit" className="btn btn-primary" data-testid="access-save" disabled={change.busy}>Save access</button>
        <button type="button" className="btn btn-danger" data-testid="access-revoke" disabled={change.busy} onClick={() => void revoke()}>Revoke links</button>
        {stored.links_revoked_at && (
          <span data-testid="access-revoked-at" className="muted small">
            Links issued before <When at={stored.links_revoked_at} /> are refused. A bucket’s own links work until they expire.
          </span>
        )}
      </div>
    </form>
  );
}
