// The Gateway page's form for one vendor, kept free of React so it is
// unit-tested. It asks for the fields and settings `GET /v1/providers` lists
// for the vendor, and saves with PATCH /v1/admin/providers/{name}: a field sent is
// set, `null` clears it, and a field left out keeps its value, so what the API
// set and the form has no field for (headers, model mapping, options)
// survives a save.
import type { CredentialFieldSpec, PatchProviderConfigRequest, ProviderCatalogEntry, ProviderConfigView } from '@litegen/sdk';

/** The form as typed. */
export interface ProviderForm {
  /** By the vendor's field names. A key left blank keeps the one stored, which is never shown back. */
  values: Record<string, string>;
  /** Blank clears the runtime value: the env/YAML config's applies, else the vendor default. */
  apiBase: string;
  enabled: boolean;
}

/** The fields that are keys, with their names in the gateway's config. The others are settings, and shown back. */
const KEYS: Record<string, 'api_key' | 'key_id' | 'key_secret'> = { key: 'api_key', key_id: 'key_id', key_secret: 'key_secret' };

export const isKey = (field: string) => field in KEYS;

/** What the form asks for: what the vendor's key is made of, then the settings that stand beside it. */
export function configFields(catalog: readonly ProviderCatalogEntry[], name: string): CredentialFieldSpec[] {
  const entry = catalog.find(p => p.name === name);
  return entry ? [...entry.fields, ...entry.settings] : [];
}

/** The map of `view` a setting stands in. Bedrock's bucket may be in either: beside the key wins, and `options` is where litegen.yaml's guide puts it. */
const mapOf = (view: ProviderConfigView, field: string): 'credentials_extra' | 'options' =>
  (field in view.credentials_extra || typeof options(view)[field] !== 'string' ? 'credentials_extra' : 'options');

const options = (view: ProviderConfigView) => (view.options ?? {}) as Record<string, unknown>;

/** The form for a vendor's config as it is: its keys blank, its settings as they are in force. */
export function providerFormOf(view: ProviderConfigView, fields: readonly CredentialFieldSpec[]): ProviderForm {
  const shown = (field: string) => (isKey(field) ? '' : field === 'region' ? view.region : (view[mapOf(view, field)] as Record<string, string>)[field]) ?? '';
  return { values: Object.fromEntries(fields.map(f => [f.key, shown(f.key)])), apiBase: view.api_base ?? '', enabled: view.enabled };
}

/** The PATCH body: what the form changed (`shown` is the form as it opened), and nothing else. */
export function providerPatchBody(view: ProviderConfigView, shown: ProviderForm, form: ProviderForm): PatchProviderConfigRequest {
  const body: PatchProviderConfigRequest = {};
  for (const [field, typed] of Object.entries(form.values)) {
    const value = typed.trim();
    if (isKey(field)) {
      if (value) body[KEYS[field]] = value;
    } else if (value !== shown.values[field].trim()) {
      if (field === 'region') body.region = value || null;
      else {
        // The map is replaced whole: what it held beside this field goes along.
        const map = mapOf(view, field);
        const whole: Record<string, unknown> = { ...(view[map] as Record<string, unknown>), ...(body[map] as Record<string, unknown>), [field]: value };
        if (!value) delete whole[field];
        Object.assign(body, { [map]: whole });
      }
    }
  }
  const base = form.apiBase.trim();
  if (base !== shown.apiBase.trim()) body.api_base = base || null;
  if (form.enabled !== shown.enabled) body.enabled = form.enabled;
  return body;
}

/** What a key file's variable can hold: a vendor's key, or one field of a key made of several. */
export const keyTargets = (catalog: readonly ProviderCatalogEntry[]): string[] =>
  catalog.flatMap(p => (p.fields.length > 1 ? p.fields.map(f => `${p.name}.${f.key}`) : [p.name]));
