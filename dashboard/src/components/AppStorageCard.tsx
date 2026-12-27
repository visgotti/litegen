import type { FormEvent } from 'react';
import type { AppStorageInfo } from '@litegen/sdk';
import { useAction } from '../hooks/useAction';
import { useFilled } from '../hooks/useFilled';
import { useLoad, type Loaded } from '../hooks/useLoad';
import { client } from '../sdk-client';
import ErrorBanner from './ErrorBanner';
import Field from './Field';
import { useConfirm } from './confirm';
import { storageBody, storageFormOf, type StorageForm } from './storage';
import { useCan } from './useCan';

/** An application's own bucket. */
export default function AppStorageCard({ appId, name }: { appId: string; name: string }) {
  const canEdit = useCan()('storage_cred:write');
  const storage = useLoad('storage', signal => client.apps.storage.get(appId, signal));
  const s = storage.data;
  return (
    <section className="card" data-testid="storage-card">
      <h3 className="card-title">Storage (your own bucket)</h3>
      <p className="mg-hint">What {name} makes is stored in a bucket of yours. Without one, it goes to the gateway&apos;s own store.</p>
      {storage.loading && <div className="mg-muted">Loading…</div>}
      {/* The form says why a save failed; nothing is saved over a bucket that could not be read. */}
      {!s && <ErrorBanner error={storage.error} testid="storage-error" onRetry={storage.reload} />}
      {s?.configured && (
        <p data-testid="storage-configured" className="mg-muted">
          Configured · bucket <strong>{s.bucket_name}</strong>{s.access_key_id_hint && <> · key <code>{s.access_key_id_hint}</code></>}
        </p>
      )}
      {s && canEdit && <BucketForm appId={appId} name={name} storage={storage} stored={s} />}
    </section>
  );
}

function BucketForm({ appId, name, storage, stored }: { appId: string; name: string; storage: Loaded<AppStorageInfo>; stored: AppStorageInfo }) {
  const canRemove = useCan()('storage_cred:delete');
  const { form, setForm, reset, save: saveForm } = useFilled(() => storageFormOf(stored));
  const change = useAction();
  const confirm = useConfirm();
  const set = (patch: Partial<StorageForm>) => setForm(f => ({ ...f, ...patch }));

  /** The form of the bucket as the server has it now, its credentials blank. */
  const shown = (now: AppStorageInfo) => {
    storage.setData(now);
    return storageFormOf(now);
  };

  const save = (e: FormEvent) => {
    e.preventDefault();
    void change.run(() => saveForm(
      async () => shown(await client.apps.storage.get(appId)),
      async sent => shown(await client.apps.storage.put(appId, storageBody(sent))),
    ), { done: 'Storage configuration saved' });
  };

  const remove = async () => {
    const yes = await confirm({
      title: `Remove the bucket ${stored.bucket_name}?`,
      body: `What ${name} makes from now on goes to the gateway’s own store, and the bucket’s credentials are deleted here. The files already in it stay, and litegen no longer reaches them.`,
      action: 'Remove storage',
    });
    if (yes) void change.run(async () => {
      await client.apps.storage.delete(appId);
      reset(shown(await client.apps.storage.get(appId)));
    }, { done: 'Storage configuration removed' });
  };

  const text = (key: 'bucket' | 'region' | 'endpoint' | 'publicUrl' | 'prefix' | 'accessKeyId' | 'secret' | 'roleArn', tid: string, label: string, rest: React.InputHTMLAttributes<HTMLInputElement> = {}) => (
    <Field small label={label}>
      <input className="input" data-testid={`storage-${tid}`} value={form[key]} autoComplete="off" {...rest} onChange={e => set({ [key]: e.target.value })} />
    </Field>
  );
  const keep = stored.configured && stored.credential_mode !== 'assume_role' ? 'leave both blank to keep' : '';

  return (
    <form className="form-stack form-narrow" onSubmit={save}>
      {text('bucket', 'bucket', 'Bucket name', { required: true })}
      {text('region', 'region', 'Region', { placeholder: 'us-east-1' })}
      {text('endpoint', 'endpoint', 'Endpoint URL (MinIO, R2, Spaces)', { placeholder: 'optional' })}
      {text('publicUrl', 'public-url', 'Custom public URL or CDN', { placeholder: 'optional' })}
      {text('prefix', 'prefix', 'Path prefix', { placeholder: 'litegen/images' })}
      <Field small label="How litegen reaches the bucket">
        <select className="input" data-testid="storage-credential-mode" value={form.credentialMode} onChange={e => set({ credentialMode: e.target.value as StorageForm['credentialMode'] })}>
          <option value="access_key">An access key pair</option>
          <option value="assume_role">A cross-account IAM role (AWS)</option>
        </select>
      </Field>
      {form.credentialMode === 'access_key' ? (
        <>
          {text('accessKeyId', 'access-key-id', 'Access key ID', { placeholder: keep })}
          {text('secret', 'secret', 'Secret access key', { type: 'password', placeholder: keep })}
        </>
      ) : (
        <>
          {text('roleArn', 'role-arn', 'Role ARN', { placeholder: 'arn:aws:iam::123456789012:role/name', required: true })}
          <p data-testid="storage-role-trust" className="mg-muted mg-small">
            The role&apos;s trust policy must trust <code data-testid="storage-principal">{stored.litegen_principal_arn ?? "litegen's AWS account"}</code> with the
            external ID <code data-testid="storage-external-id">{stored.external_id ?? '(set a secrets key)'}</code>. litegen assumes the role when you save.
          </p>
        </>
      )}
      <label className="toggle-row">
        <input type="checkbox" data-testid="storage-fallback" checked={form.fallback} onChange={e => set({ fallback: e.target.checked })} />
        While the bucket can&apos;t be reached, keep this app&apos;s files in litegen&apos;s own store
      </label>
      <ErrorBanner error={change.error} testid="storage-error" />
      <div className="row-actions">
        <button type="submit" className="btn btn-primary" data-testid="storage-save" disabled={change.busy}>Save storage</button>
        {stored.configured && canRemove && (
          <button type="button" className="btn btn-danger" data-testid="storage-remove" disabled={change.busy} onClick={() => void remove()}>Remove storage</button>
        )}
      </div>
    </form>
  );
}
