// An app's own bucket (docs/storage-access.md): the form behind the
// Organization page's storage panel, kept free of React so it is unit-tested.
// What a value may be is the server's to say.
import type { AppStorageInfo, PutAppStorageRequest } from '@litegen/sdk';

/** The storage form as typed. */
export interface StorageForm {
  bucket: string;
  region: string;
  endpoint: string;
  publicUrl: string;
  prefix: string;
  /** Blank with `secret` blank too: the pair stored now stays. */
  accessKeyId: string;
  secret: string;
  /** How litegen reaches the bucket: a key pair, or a cross-account IAM role. */
  credentialMode: 'access_key' | 'assume_role';
  roleArn: string;
  /** Whether litegen's own store keeps the app's files while the bucket can't be reached. */
  fallback: boolean;
}

/** The form for the bucket as it is stored; the credentials are never shown back. */
export function storageFormOf(s: AppStorageInfo): StorageForm {
  return {
    bucket: s.bucket_name ?? '',
    region: s.region ?? '',
    endpoint: s.endpoint_url ?? '',
    publicUrl: s.custom_public_url ?? '',
    prefix: s.path_prefix ?? '',
    accessKeyId: '',
    secret: '',
    credentialMode: s.credential_mode === 'assume_role' ? 'assume_role' : 'access_key',
    roleArn: s.role_arn ?? '',
    fallback: s.fallback_to_litegen_store ?? true,
  };
}

/** The request body for the form. A field left blank is left out, half a key pair included: the server says it wants both. */
export function storageBody(form: StorageForm): PutAppStorageRequest {
  const typed = {
    region: form.region,
    endpoint_url: form.endpoint,
    custom_public_url: form.publicUrl,
    path_prefix: form.prefix,
    ...(form.credentialMode === 'assume_role' ? { role_arn: form.roleArn } : { access_key_id: form.accessKeyId, secret_access_key: form.secret }),
  };
  return {
    bucket_name: form.bucket.trim(),
    credential_mode: form.credentialMode,
    fallback_to_litegen_store: form.fallback,
    ...Object.fromEntries(Object.entries(typed).map(([k, v]) => [k, v.trim()]).filter(([, v]) => v !== '')),
  };
}
