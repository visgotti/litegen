// The Gateway page's settings (docs/gateway-settings.md): the form and its
// checks, kept free of React so they are unit-tested. Every range is the
// server's, read from the settings it serves (`GatewaySettingsView.limits`); a
// rule between two settings (`retry_max_backoff_ms` at least
// `retry_backoff_ms`) is the server's to say, in its 400.
import type { GatewaySettingLimits, GatewaySettings, GatewaySettingsView } from '@litegen/sdk';
import { lengthText } from '../dates';
import { formatCost } from '../money';
import { numberIn, wholeIn } from '../numbers';
import { accessBody, accessFormOf, type AccessForm } from './access';
import { durationLabel } from './limits';

/** The form as typed: `''` in any field follows `litegen.yaml`. */
export interface RuntimeForm {
  cacheEnabled: '' | 'on' | 'off';
  /** `cache_charge_hits`: whether a hit is charged the cached answer's price. */
  cacheChargeHits: '' | 'on' | 'off';
  cacheTtl: string;
  cacheMaxItems: string;
  /** `cache_max_bytes`: about how much memory the cached answers may take, in bytes. */
  cacheMaxBytes: string;
  retries: string;
  backoffMs: string;
  maxBackoffMs: string;
  vendorTimeout: string;
  breakerThreshold: string;
  breakerOpenFor: string;
}

type RuntimeFields = Pick<
  GatewaySettings,
  | 'cache_enabled' | 'cache_charge_hits' | 'cache_ttl_seconds' | 'cache_max_items' | 'cache_max_bytes'
  | 'retry_max_retries' | 'retry_backoff_ms' | 'retry_max_backoff_ms'
  | 'vendor_timeout_seconds' | 'circuit_breaker_threshold' | 'circuit_breaker_open_for_seconds'
>;

/** The fields to send, every one (`PUT /v1/admin/settings` clears what it isn't sent), or why not. */
export function runtimeBody(
  f: RuntimeForm,
  limits?: Partial<GatewaySettingLimits>,
): { body?: Required<{ [K in keyof RuntimeFields]: RuntimeFields[K] }>; error?: string } {
  const l = limits ?? {};
  const checks = {
    cache_ttl_seconds: wholeIn(f.cacheTtl, 'Answers kept for (seconds)', l.cache_ttl_seconds),
    cache_max_items: wholeIn(f.cacheMaxItems, 'Answers at most', l.cache_max_items),
    cache_max_bytes: wholeIn(f.cacheMaxBytes, 'Memory, each replica (bytes)', l.cache_max_bytes),
    retry_max_retries: wholeIn(f.retries, 'Retries', l.retry_max_retries),
    retry_backoff_ms: wholeIn(f.backoffMs, 'First wait (ms)', l.retry_backoff_ms),
    retry_max_backoff_ms: wholeIn(f.maxBackoffMs, 'Longest wait (ms)', l.retry_max_backoff_ms),
    vendor_timeout_seconds: wholeIn(f.vendorTimeout, 'Provider timeout (seconds)', l.vendor_timeout_seconds),
    circuit_breaker_threshold: wholeIn(f.breakerThreshold, 'Failures in a row', l.circuit_breaker_threshold),
    circuit_breaker_open_for_seconds: wholeIn(f.breakerOpenFor, 'Left alone for (seconds)', l.circuit_breaker_open_for_seconds),
  };
  for (const v of Object.values(checks)) {
    if (typeof v === 'string') return { error: v };
  }
  return {
    body: {
      cache_enabled: f.cacheEnabled === '' ? null : f.cacheEnabled === 'on',
      cache_charge_hits: f.cacheChargeHits === '' ? null : f.cacheChargeHits === 'on',
      ...(checks as Record<keyof typeof checks, number | null>),
    },
  };
}

/**
 * The whole `PUT /v1/admin/settings` body: every field the server sent
 * (`stored`), with the form's edits over it. The PUT clears what it is not
 * sent, so a setting this page has no field for — one the server gained
 * after the page was written — survives a save (registry NEW 5).
 */
export function settingsBody(stored: Partial<GatewaySettings>, edits: Partial<GatewaySettings>): Partial<GatewaySettings> {
  return { ...stored, ...edits };
}

/** The `encrypt_provider_credentials` select: `'on'`, or `''` for off (the default). */
export function sealFormOf(s: Partial<GatewaySettings>): '' | 'on' {
  return s.encrypt_provider_credentials === true ? 'on' : '';
}

/** What to send for it: unchanged, what is stored; switched on, `true`;
 *  switched off, `null` (the default, off). */
export function sealValue(form: '' | 'on', stored: boolean | null | undefined): boolean | null {
  if (form === sealFormOf({ encrypt_provider_credentials: stored })) return stored ?? null;
  return form === 'on' ? true : null;
}

const text = (v: number | null | undefined) => (v === null || v === undefined ? '' : String(v));

/** A byte count in MiB: `256 MiB`, `1.5 MiB`. */
const mib = (bytes: number) => `${(bytes / 1_048_576).toLocaleString('en-US', { maximumFractionDigits: 1 })} MiB`;

/** What holds whoever has no limits of their own, in words, wherever it is set. */
export function defaultBudget(b: { max_budget_usd: number; budget_duration?: string | null } | null | undefined): string {
  if (!b) return 'no budget';
  if (!b.budget_duration) return `${formatCost(b.max_budget_usd)} in all`;
  const window = durationLabel(b.budget_duration);
  return `${formatCost(b.max_budget_usd)} ${window === b.budget_duration ? `every ${window}` : window.toLowerCase()}`;
}

/** The cache in force, as the server serves it, and what it holds now. */
export function cacheSummary(c: GatewaySettingsView['effective_cache'], entries: number): string {
  return `${c.enabled ? 'on' : 'off'} · answers kept ${lengthText(c.ttl_seconds)} · up to ${c.max_items.toLocaleString('en-US')} in ${mib(c.max_bytes)}`
    + ` · hits ${c.charge_hits ? 'charged' : 'free'} · ${entries.toLocaleString('en-US')} cached now`;
}

/** The form for what the gateway stores. */
export function runtimeFormOf(s: Partial<GatewaySettings>): RuntimeForm {
  return {
    cacheEnabled: s.cache_enabled === true ? 'on' : s.cache_enabled === false ? 'off' : '',
    cacheChargeHits: s.cache_charge_hits === true ? 'on' : s.cache_charge_hits === false ? 'off' : '',
    cacheTtl: text(s.cache_ttl_seconds),
    cacheMaxItems: text(s.cache_max_items),
    cacheMaxBytes: text(s.cache_max_bytes),
    retries: text(s.retry_max_retries),
    backoffMs: text(s.retry_backoff_ms),
    maxBackoffMs: text(s.retry_max_backoff_ms),
    vendorTimeout: text(s.vendor_timeout_seconds),
    breakerThreshold: text(s.circuit_breaker_threshold),
    breakerOpenFor: text(s.circuit_breaker_open_for_seconds),
  };
}

/** Every setting on the page, as typed: a blank field follows `litegen.yaml`. */
export interface SettingsForm {
  markup: string;
  webhook: string;
  endUserBudget: string;
  endUserWindow: string;
  /** `default_org_max_budget_usd`: what an organization without limits of the operator's may spend on the gateway's vendor keys. */
  orgBudget: string;
  orgWindow: string;
  /** `encrypt_provider_credentials`. */
  seal: '' | 'on';
  /** Who may open stored files, for applications with no setting of their own. */
  access: AccessForm;
  runtime: RuntimeForm;
}

export function settingsFormOf(s: Partial<GatewaySettings>): SettingsForm {
  return {
    markup: text(s.cost_markup_percent),
    webhook: s.alert_webhook_url ?? '',
    endUserBudget: text(s.default_end_user_max_budget_usd),
    endUserWindow: s.default_end_user_budget_duration ?? '',
    orgBudget: text(s.default_org_max_budget_usd),
    orgWindow: s.default_org_budget_duration ?? '',
    seal: sealFormOf(s),
    access: accessFormOf({
      mode: s.storage_access_mode,
      owner_scope: s.storage_access_owner_scope,
      signed_url_ttl_seconds: s.storage_access_signed_url_ttl_seconds,
      keep_outputs: s.storage_access_keep_outputs,
      retention_days: s.storage_access_retention_days,
      signed_links: s.storage_access_signed_links,
    }),
    runtime: runtimeFormOf(s),
  };
}

/** The whole body that saves the form over what is `stored`, or why it can't be sent. */
export function settingsUpdate(form: SettingsForm, stored: Partial<GatewaySettings>, limits?: Partial<GatewaySettingLimits>): { body?: Partial<GatewaySettings>; error?: string } {
  const markup = numberIn(form.markup, 'Cost markup', limits?.cost_markup_percent);
  if (typeof markup === 'string') return { error: markup };
  const budget = numberIn(form.endUserBudget, 'The budget of an end user', { min: 0 });
  if (typeof budget === 'string') return { error: budget };
  const orgBudget = numberIn(form.orgBudget, 'The budget of an organization', { min: 0 });
  if (typeof orgBudget === 'string') return { error: orgBudget };
  const files = accessBody(form.access, { ttl: limits?.storage_access_signed_url_ttl_seconds, retentionDays: limits?.storage_access_retention_days });
  if (!files.body) return { error: files.error };
  const runtime = runtimeBody(form.runtime, limits);
  if (!runtime.body) return { error: runtime.error };
  return {
    body: settingsBody(stored, {
      cost_markup_percent: markup,
      alert_webhook_url: form.webhook.trim() || null,
      default_end_user_max_budget_usd: budget,
      default_end_user_budget_duration: form.endUserWindow.trim() || null,
      default_org_max_budget_usd: orgBudget,
      default_org_budget_duration: form.orgWindow.trim() || null,
      encrypt_provider_credentials: sealValue(form.seal, stored.encrypt_provider_credentials),
      storage_access_mode: files.body.mode ?? null,
      storage_access_owner_scope: files.body.owner_scope ?? null,
      storage_access_signed_url_ttl_seconds: files.body.signed_url_ttl_seconds ?? null,
      storage_access_keep_outputs: files.body.keep_outputs ?? null,
      storage_access_retention_days: files.body.retention_days ?? null,
      storage_access_signed_links: files.body.signed_links ?? null,
      ...runtime.body,
    }),
  };
}
