import { describe, expect, it } from 'vitest';
import type { CredentialFieldSpec, ProviderCatalogEntry, ProviderConfigView } from '@litegen/sdk';
import { configFields, keyTargets, providerFormOf, providerPatchBody } from './provider-config';

// The Gateway page's Configure form saves with PATCH /v1/admin/providers/{name}
// (fields sent are set, null clears, a field left out keeps its value), so a
// save changes what the form changed and nothing else: headers, model mapping
// and options set through the API survive it.

const ONE: CredentialFieldSpec[] = [{ key: 'key', label: 'API key', secret: true }];
const PAIR: CredentialFieldSpec[] = [
  { key: 'key_id', label: 'Access key ID', secret: false },
  { key: 'key_secret', label: 'Secret access key', secret: true },
  { key: 'region', label: 'Region', secret: false, optional: true },
];
const view = (over: Partial<ProviderConfigView> = {}) => ({ name: 'openai', enabled: true, api_base: 'https://proxy.example/v1', credentials_extra: {}, ...over }) as ProviderConfigView;
const shown = providerFormOf(view(), ONE);
const patch = (from: typeof shown, to: typeof shown, of = view()) => providerPatchBody(of, from, to);

describe('the form for a vendor', () => {
  it('asks for the vendor’s own fields; keys are never shown back, settings are', () => {
    expect(shown).toEqual({ values: { key: '' }, apiBase: 'https://proxy.example/v1', enabled: true });
    expect(providerFormOf(view({ region: 'eu-west-1', api_base: null }), PAIR)).toEqual({ values: { key_id: '', key_secret: '', region: 'eu-west-1' }, apiBase: '', enabled: true });
  });

  it('asks for what stands beside the key too, and for nothing before the vendor’s fields are known', () => {
    const settings: CredentialFieldSpec[] = [{ key: 'workspace_id', label: 'Workspace', secret: false, optional: true }];
    const catalog = [{ name: 'fal', fields: ONE, settings: [] as CredentialFieldSpec[] }, { name: 'alibaba', fields: ONE, settings }] as ProviderCatalogEntry[];
    expect(configFields(catalog, 'alibaba').map(f => f.key)).toEqual(['key', 'workspace_id']);
    expect(configFields(catalog, 'fal')).toEqual(ONE);
    expect(configFields(catalog, 'bedrock')).toEqual([]);
  });
});

describe('what a save sends', () => {
  it('is only what the form changed', () => {
    expect(patch(shown, shown)).toEqual({});
    expect(patch(shown, { ...shown, apiBase: 'https://other.example/v1' })).toEqual({ api_base: 'https://other.example/v1' });
    expect(patch(shown, { ...shown, enabled: false })).toEqual({ enabled: false });
  });

  it('is a typed key under its name in the config, and none for a blank one: the stored key stays', () => {
    expect(patch(shown, { ...shown, values: { key: ' sk-new ' } })).toEqual({ api_key: 'sk-new' });
    expect(patch(shown, { ...shown, values: { key: '   ' } })).toEqual({});
    const pair = providerFormOf(view({ region: 'eu-west-1' }), PAIR);
    expect(patch(pair, { ...pair, values: { key_id: 'AKIA', key_secret: 's', region: '' } })).toEqual({ key_id: 'AKIA', key_secret: 's', region: null });
  });

  it('keeps what a vendor setting shares its map with', () => {
    const fields = [...ONE, { key: 'workspace_id', label: 'Workspace', secret: false, optional: true }];
    const of = view({ credentials_extra: { workspace_id: 'llm-1', team: 'media' } });
    const form = providerFormOf(of, fields);
    expect(form.values.workspace_id).toBe('llm-1');
    expect(patch(form, { ...form, values: { ...form.values, workspace_id: 'llm-2' } }, of)).toEqual({ credentials_extra: { workspace_id: 'llm-2', team: 'media' } });
    expect(patch(form, { ...form, values: { ...form.values, workspace_id: '' } }, of)).toEqual({ credentials_extra: { team: 'media' } });
  });

  it('leaves a setting in the map it was made in, and what stands beside the key wins', () => {
    const fields = [...PAIR, { key: 's3_output_uri', label: 'Bucket', secret: false, optional: true }];
    const [bucket, proxy] = ['s3://ours/videos', 'https://s3.example'];
    const of = view({ options: { s3_output_uri: bucket, s3_api_base: proxy } });
    const form = providerFormOf(of, fields);
    expect(form.values.s3_output_uri).toBe(bucket);
    expect(patch(form, form, of)).toEqual({});
    expect(patch(form, { ...form, values: { ...form.values, s3_output_uri: 's3://other' } }, of)).toEqual({ options: { s3_output_uri: 's3://other', s3_api_base: proxy } });
    expect(patch(form, { ...form, values: { ...form.values, s3_output_uri: '' } }, of)).toEqual({ options: { s3_api_base: proxy } });
    expect(providerFormOf(view({ options: { s3_output_uri: bucket }, credentials_extra: { s3_output_uri: 's3://key' } }), fields).values.s3_output_uri).toBe('s3://key');
    const unset = view({ options: null });
    const blank = providerFormOf(unset, fields);
    expect(patch(blank, { ...blank, values: { ...blank.values, s3_output_uri: bucket } }, unset)).toEqual({ credentials_extra: { s3_output_uri: bucket } });
  });

  it("clears an emptied base URL, so the config's value applies, else the vendor default", () => {
    expect(patch(shown, { ...shown, apiBase: '  ' })).toEqual({ api_base: null });
  });

  it('is a base URL shown with its user info redacted only once it is edited', () => {
    // GET serves `https://[redacted]@host/v1`; left as shown, the URL in force stays.
    const redacted = providerFormOf(view({ api_base: 'https://[redacted]@gw.example/v1' }), ONE);
    expect(patch(redacted, { ...redacted, enabled: false })).toEqual({ enabled: false });
    expect(patch(redacted, { ...redacted, apiBase: 'https://gw.example/v2' })).toEqual({ api_base: 'https://gw.example/v2' });
  });
});

describe('what a variable of a key file can hold', () => {
  it('is a vendor’s key, or each part of a key made of several, by the names the import takes', () => {
    const catalog = [{ name: 'fal', fields: ONE }, { name: 'bedrock', fields: PAIR }] as ProviderCatalogEntry[];
    expect(keyTargets(catalog)).toEqual(['fal', 'bedrock.key_id', 'bedrock.key_secret', 'bedrock.region']);
  });
});
