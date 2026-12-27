import { describe, it, expect } from 'vitest';
import type { AppStorageInfo } from '@litegen/sdk';
import { storageBody, storageFormOf, type StorageForm } from './storage';

const FORM: StorageForm = {
  bucket: ' media ', region: '', endpoint: '', publicUrl: '', prefix: '',
  accessKeyId: '', secret: '', credentialMode: 'access_key', roleArn: '', fallback: true,
};

describe('storageBody', () => {
  it('leaves out what was left blank: the server keeps the stored key pair and has its own defaults', () => {
    expect(storageBody(FORM)).toEqual({ bucket_name: 'media', credential_mode: 'access_key', fallback_to_litegen_store: true });
    expect(storageBody({ ...FORM, region: ' eu-west-1 ', prefix: 'out' })).toMatchObject({ region: 'eu-west-1', path_prefix: 'out' });
  });

  it('sends a key pair as typed, half of one too: the server refuses that in its words', () => {
    expect(storageBody({ ...FORM, accessKeyId: 'AKIA1', secret: 's3cret' })).toMatchObject({ access_key_id: 'AKIA1', secret_access_key: 's3cret' });
    const half = storageBody({ ...FORM, secret: 's3cret' });
    expect(half.secret_access_key).toBe('s3cret');
    expect(half).not.toHaveProperty('access_key_id');
  });

  it('sends a role, and no keys, in role mode', () => {
    const body = storageBody({ ...FORM, credentialMode: 'assume_role', roleArn: ' arn:aws:iam::123456789012:role/litegen ', accessKeyId: 'AKIA1', secret: 's' });
    expect(body).toMatchObject({ credential_mode: 'assume_role', role_arn: 'arn:aws:iam::123456789012:role/litegen' });
    expect(body).not.toHaveProperty('access_key_id');
    expect(body).not.toHaveProperty('secret_access_key');
  });

  it('says whether litegen\'s store may stand in', () => {
    expect(storageBody({ ...FORM, fallback: false }).fallback_to_litegen_store).toBe(false);
  });
});

describe('storageFormOf', () => {
  it('shows what is stored, and the credentials as blank fields', () => {
    const stored = { configured: true, bucket_name: 'media', region: 'eu-west-1', access_key_id_hint: '…1234', credential_mode: 'access_key', fallback_to_litegen_store: false } as AppStorageInfo;
    expect(storageFormOf(stored)).toEqual({ ...FORM, bucket: 'media', region: 'eu-west-1', fallback: false });
  });

  it('is empty for an app with no bucket', () => {
    expect(storageFormOf({ configured: false } as AppStorageInfo)).toEqual({ ...FORM, bucket: '' });
  });
});
