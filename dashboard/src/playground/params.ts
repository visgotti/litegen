import type { ModelSchema, ParamSpec, ImageGenerationRequest, ReferenceImage } from '@litegen/sdk';
import type { MediaKind, MergedExtra, MergedParam, MergedRole, RefEntry, SharedFormState } from './types';

/** Loosely-typed spec access — ParamSpec is a kind-tagged union whose nested
 *  size/mode shape is awkward to narrow; we read fields defensively (same style
 *  as the existing Playground). */
type AnySpec = { kind: string; [k: string]: unknown };

/** A served schema's specs, by name: the API's document leaves what they hold open. */
const specsOf = (specs: Record<string, unknown> | undefined) => (specs ?? {}) as Record<string, AnySpec>;

/** Which of the chosen models take something: "all", or their names. '' with one model, where there is nothing to tell apart. */
export function appliesTo(models: readonly string[], chosen: number): string {
  if (chosen < 2) return '';
  return models.length === chosen ? 'all' : models.map(m => m.split('/').pop()).join(', ');
}

/** ["WxH", ...] options for a size param of mode "enum"; [] otherwise. */
export function sizeEnumOptions(spec: ParamSpec): string[] {
  const s = spec as unknown as AnySpec;
  if (s.kind === 'size' && s.mode === 'enum' && Array.isArray(s.values)) {
    return (s.values as Array<[number, number]>).map(v => `${v[0]}x${v[1]}`);
  }
  return [];
}

/** A non-empty trimmed string, else null. Spec fields come from an
 *  unvalidated schema payload, so a non-string is treated as absent. */
function nonEmpty(v: unknown): string | null {
  if (typeof v !== 'string') return null;
  const t = v.trim();
  return t === '' ? null : t;
}

function stringList(v: unknown): string[] {
  return Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [];
}

function numberList(v: unknown): number[] {
  return Array.isArray(v) ? v.filter((x): x is number => typeof x === 'number') : [];
}

/**
 * Human-facing label for a param row: the schema's declared `label` (every
 * ParamSpec variant may carry one so clients need not show raw API keys),
 * else the key humanised — `target_polycount` → `Target polycount`.
 */
export function paramLabel(name: string, spec: ParamSpec): string {
  const declared = nonEmpty((spec as unknown as AnySpec).label);
  if (declared) return declared;
  const words = name.split('_').filter(Boolean).join(' ').toLowerCase();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** The schema's declared help text for a param, or null when it has none. */
export function paramDescription(spec: ParamSpec): string | null {
  return nonEmpty((spec as unknown as AnySpec).description);
}

/**
 * What a control shows before the user touches it: the schema's declared
 * default where there is one, else "unset" ('' — rendered as a placeholder or
 * a "Model default" option). Display only — an untouched param is never sent
 * (see `SharedFormState.params`), so nothing here can override a model's own
 * default. That is why there is no fallback to an int's minimum or an enum's
 * first member: the old fallback put `target_polycount: 100` on every 3D
 * request and `steps` at its minimum on image ones.
 */
export function defaultForSpec(spec: ParamSpec): unknown {
  const s = spec as unknown as AnySpec;
  switch (s.kind) {
    case 'bool': return typeof s.default === 'boolean' ? s.default : false;
    case 'int':
    case 'float': return typeof s.default === 'number' ? s.default : '';
    case 'string': return typeof s.default === 'string' ? s.default : '';
    // The served default: for `output_formats`, `GET /v1/models/{id}` serves
    // the list an omitted value resolves to, so the page invents none.
    case 'string_array': return stringList(s.default);
    case 'aspect_ratio': return typeof s.default === 'string' ? s.default : '';
    case 'size': return '';
    case 'seed': return ''; // empty = random
    default: return '';
  }
}

// ─── output_formats: the provider-job budget ─────────────────────────────────
//
// `max_items` on a set param counts PROVIDER JOBS, not deliverables. litegen
// derives containers locally from any one it can read, and the server lists
// exactly those in `derivable_values` (served on GET /v1/models/{id}): any
// subset of them costs ONE job. A format litegen cannot convert would be a job
// of its own. Since litegen converts between all eleven of its containers
// (docs/superpowers/3d-format-conversion.md) every served format is derivable
// and the cap cannot bind — `allShareOneJob` — but the rule stands for a model
// that offers one it cannot. Which formats are derivable is the server's
// knowledge; the client only applies the rule it is handed.

/** The formats the server says share one provider job; [] when it says none. */
export function derivableValues(spec: ParamSpec | AnySpec): string[] {
  return stringList((spec as AnySpec).derivable_values);
}

/** How many provider jobs a set of formats costs. */
export function vendorJobsNeeded(selected: string[], derivable: string[]): number {
  const shared = new Set(derivable);
  const ownJob = selected.filter(f => !shared.has(f)).length;
  return ownJob + (selected.some(f => shared.has(f)) ? 1 : 0);
}

/**
 * Whether every format on offer shares the one provider job — so no selection
 * can exceed the budget. Since litegen converts between all its containers
 * locally, that is the common case: the cap is worth stating only when it can
 * actually bind.
 */
export function allShareOneJob(spec: ParamSpec | AnySpec): boolean {
  const ev = stringList((spec as AnySpec).enum_values);
  const shared = new Set(derivableValues(spec));
  return ev.length > 0 && ev.every(f => shared.has(f));
}

/** Whether adding `candidate` to `chosen` stays inside the spec's job budget. */
export function canAddToSet(spec: ParamSpec | AnySpec, chosen: string[], candidate: string): boolean {
  const max = (spec as AnySpec).max_items;
  if (typeof max !== 'number') return true;
  return vendorJobsNeeded([...chosen, candidate], derivableValues(spec)) <= max;
}

function intersect(a: string[], b: string[]): string[] {
  const set = new Set(b);
  return a.filter(x => set.has(x));
}
/** What both lists hold; one that is missing, or empty, takes anything. Undefined when neither lists. */
function common<T>(a: T[], b: T[], same = (x: T, y: T) => x === y): T[] | undefined {
  if (a.length && b.length) return a.filter(x => b.some(y => same(x, y)));
  return a.length ? a : b.length ? b : undefined;
}
function maxDefined(a?: number, b?: number): number | undefined {
  if (a == null) return b;
  if (b == null) return a;
  return Math.max(a, b);
}
function minDefined(a?: number, b?: number): number | undefined {
  if (a == null) return b;
  if (b == null) return a;
  return Math.min(a, b);
}

const isNumber = (s: AnySpec) => s.kind === 'int' || s.kind === 'float';

/** Whether two specs can be one control: the same kind, or whole numbers and any numbers. */
const mergeable = (a: AnySpec, b: AnySpec) => a.kind === b.kind || (isNumber(a) && isNumber(b));

type Size = [number, number];
const sizeList = (s: AnySpec): Size[] => (s.mode === 'enum' && Array.isArray(s.values) ? (s.values as Size[]) : []);

/**
 * Merge two specs (`mergeable`) into the most-restrictive single spec; null
 * when no value is in both, as with clips of 5 or 10 seconds and of 6 or 8.
 */
function mergeSpec(a: AnySpec, b: AnySpec): AnySpec | null {
  const out: AnySpec = { ...a };
  if ('min' in a || 'min' in b) out.min = maxDefined(a.min as number, b.min as number);
  if ('max' in a || 'max' in b) out.max = minDefined(a.max as number, b.max as number);
  if (isNumber(a)) {
    if (b.kind === 'int') out.kind = 'int';
    const { min, max } = out as { min?: number | null; max?: number | null };
    if (min != null && max != null && min > max) return null;
    // Listed numbers: offer what every listing model takes, of what the ranges
    // of the others allow.
    const values = common(numberList(a.values), numberList(b.values))?.filter(v => (min == null || v >= min) && (max == null || v <= max));
    if (values) out.values = values;
    if (values?.length === 0) return null;
  }
  for (const list of ['enum_values', 'allowed'] as const) {
    // For a string, an empty list is no list: any text will do.
    const both = common(stringList(a[list]), stringList(b[list]));
    if (both) out[list] = both;
    if (both?.length === 0) return null;
  }
  if (a.kind === 'string_array' && b.kind === 'string_array') {
    // Most-restrictive wins, same as numeric bounds: offering a cap one of the
    // selected models cannot honour would let a Compare run be rejected at
    // submit with `param_too_many`.
    out.max_items = minDefined(a.max_items as number, b.max_items as number);
    // A format shares a job only if it does so on EVERY selected model; a
    // model that declares no derivable set counts each format as its own job.
    if (Array.isArray(a.derivable_values) && Array.isArray(b.derivable_values)) {
      out.derivable_values = intersect(derivableValues(a), derivableValues(b));
    } else {
      delete out.derivable_values;
    }
    // `enum_values` was intersected above, so a default carried over from `a`
    // can now name a container no longer on offer.
    if (Array.isArray(out.default) && Array.isArray(out.enum_values)) {
      out.default = intersect(out.default as string[], out.enum_values as string[]);
    }
  }
  if (a.kind === 'size') {
    const values = common(sizeList(a), sizeList(b), (x, y) => x[0] === y[0] && x[1] === y[1]);
    if (values?.length === 0) return null;
    if (values) return { ...(a.mode === 'enum' ? a : b), values };
  }
  return out;
}

/** Params with dedicated controls of their own, never rendered as a merged row. */
const DEDICATED = new Set(['seed']);

/** Union of params across selected schemas. One MergedParam per distinct name;
 *  numeric bounds intersected, enum/allowed intersected, applicability tracked.
 *  `skip` names params the caller renders its own control for. */
export function mergeParams(
  schemasById: Record<string, ModelSchema>,
  skip: ReadonlySet<string> = DEDICATED,
): MergedParam[] {
  const byName = new Map<string, { spec: AnySpec; models: string[]; apart?: boolean; mixed?: boolean }>();
  for (const [modelId, schema] of Object.entries(schemasById)) {
    const params = paramsOf(schema);
    for (const [name, rawSpec] of Object.entries(params)) {
      if (skip.has(name)) continue;
      const spec = rawSpec as AnySpec;
      const existing = byName.get(name);
      if (!existing) {
        byName.set(name, { spec: { ...spec }, models: [modelId] });
      } else {
        existing.models.push(modelId);
        if (existing.apart || !mergeable(existing.spec, spec)) continue;
        // The formats of a set are merged with their default (`mergeSpec`).
        existing.mixed ||= spec.kind !== 'string_array' && (existing.spec.default ?? null) !== (spec.default ?? null);
        const merged = mergeSpec(existing.spec, spec);
        if (merged) existing.spec = merged;
        else existing.apart = true;
        if (existing.mixed) delete existing.spec.default;
      }
    }
  }
  // Stable order: prompt-adjacent common params first, then alpha.
  const PRIORITY = ['negative_prompt', 'output_formats', 'size', 'aspect_ratio', 'style', 'quality', 'steps', 'guidance_scale', 'strength'];
  return [...byName.entries()]
    .map(([name, { spec, models, apart, mixed }]) => ({ name, spec: spec as unknown as ParamSpec, models, ...(apart && { apart }), ...(mixed && { mixed }) }))
    .sort((a, b) => {
      const ia = PRIORITY.indexOf(a.name);
      const ib = PRIORITY.indexOf(b.name);
      if (ia !== -1 || ib !== -1) return (ia === -1 ? 99 : ia) - (ib === -1 ? 99 : ib);
      return a.name.localeCompare(b.name);
    });
}

/** The values a merged spec lists, as a control holds them; [] when it takes any. */
function listed(spec: AnySpec): string[] {
  switch (spec.kind) {
    case 'int':
    case 'float': return numberList(spec.values).map(String);
    case 'string': return stringList(spec.enum_values);
    case 'aspect_ratio': return stringList(spec.allowed);
    case 'size': return sizeEnumOptions(spec as unknown as ParamSpec);
    default: return [];
  }
}

/**
 * The values set, but for those the models chosen don't all take any more:
 * 10 seconds, picked for one that makes clips of 5 or 10, once another that
 * makes 5 or 8 is compared with it. The control shows none, so none is sent.
 */
export function stillOffered(merged: readonly MergedParam[], set: Record<string, unknown>): Record<string, unknown> {
  const gone = new Set(merged.filter(p => {
    const values = listed(p.spec as unknown as AnySpec);
    return p.apart || (values.length > 0 && p.name in set && !values.includes(String(set[p.name])));
  }).map(p => p.name));
  return Object.fromEntries(Object.entries(set).filter(([name]) => !gone.has(name)));
}

/**
 * A value as one model is sent it; `undefined` leaves the param off for that
 * model. A number goes as typed, in its bounds or not: the server's check
 * says what the model takes (N5). In a Compare run (`compare`), one shared
 * value meets several models, so a model that lists its values is sent only
 * one it lists, and otherwise applies its own default; Single mode
 * sends the value picked, and the server says why it will not do.
 */
export function clampToSpec(spec: AnySpec, value: unknown, opts: { compare?: boolean } = {}): unknown {
  if ((spec.kind === 'int' || spec.kind === 'float') && typeof value === 'number') {
    const listed = numberList(spec.values);
    if (opts.compare && listed.length) return listed.includes(value) ? value : undefined;
    return value;
  }
  // Compare mode shares one value across models that declare different sets, so
  // a `string_array` has to be narrowed to each model's own — otherwise picking
  // `stl` for one model makes every other model in the run fail validation with
  // `param_enum_mismatch` before anything is generated. Then the job budget:
  // formats are kept in order while they still fit, so a set one model could
  // serve from a single job is not cut down for it.
  if (spec.kind === 'string_array' && Array.isArray(value)) {
    const ev = stringList(spec.enum_values);
    const out: string[] = [];
    for (const f of value as string[]) {
      if (ev.includes(f) && canAddToSet(spec, out, f)) out.push(f);
    }
    return out;
  }
  return value;
}

// ─── The fields a model takes ────────────────────────────────────────────────

/**
 * A model's params: what it declares (`params`), plus the request fields
 * litegen applies to it itself (`litegen_params`, served by
 * `GET /v1/models/{id}`: placement on a 3D model, mask growth and kept pixels
 * on an image edit), each with the bounds the server holds it to. The
 * page derives none from the model's shape. A declared param keeps its own
 * spec; the server serves no name in both maps.
 */
export function paramsOf(schema: ModelSchema | undefined): Record<string, AnySpec> {
  return { ...specsOf(schema?.litegen_params), ...specsOf(schema?.params) };
}

// ─── Structured params: the draft a control edits, the value the wire takes ──

/** Param kinds whose value is an object or a list the control builds up. */
export const STRUCTURED = new Set([
  'region', 'expand', 'time_range', 'palette', 'layout', 'animation_list',
  'source_model', 'source_video', 'segmentation_prompts',
]);

type Draft = Record<string, unknown>;

const isDraft = (v: unknown): v is Draft => v != null && typeof v === 'object' && !Array.isArray(v);
const drafts = (v: unknown): Draft[] => (Array.isArray(v) ? v.filter(isDraft) : []);
const text = (v: unknown): string => (typeof v === 'string' ? v.trim() : typeof v === 'number' ? String(v) : '');
/** A typed number, or NaN when the field is blank or not a number. */
const num = (v: unknown): number => (text(v) === '' ? NaN : Number(text(v)));
/** A box draft (a region, a layout box, a segmentation box) once all four of
 *  its numbers are typed, as typed; else undefined. Whether they are whole
 *  pixels or fractions, inside the image or canvas, with an area, is the
 *  server's to say (N4). */
export function boxOf(d: Draft): { x: number; y: number; w: number; h: number } | undefined {
  const [x, y, w, h] = ['x', 'y', 'w', 'h'].map(k => num(d[k]));
  return [x, y, w, h].every(Number.isFinite) ? { x, y, w, h } : undefined;
}

/**
 * The wire form of a structured param's draft, or undefined while it is not
 * complete enough to send. Incomplete is "unset", never a half-filled object
 * the server would only reject. A complete value goes as typed: whether it
 * is in range is the server's to say, in its words (N4).
 */
export function wireValue(spec: AnySpec, value: unknown): unknown {
  const max = typeof spec.max_items === 'number' ? spec.max_items : Infinity;
  switch (spec.kind) {
    case 'region':
      // Pixels of the init image, top-left origin.
      return isDraft(value) ? boxOf(value) : undefined;
    case 'expand': {
      // Pixels to add to each side: once one is typed, a side left blank
      // adds none.
      if (!isDraft(value)) return undefined;
      const typed = ['left', 'top', 'right', 'bottom'].map(k => text(value[k]));
      if (typed.every(s => s === '')) return undefined;
      const sides = typed.map(s => (s === '' ? 0 : Number(s)));
      if (!sides.every(Number.isFinite)) return undefined;
      const [left, top, right, bottom] = sides;
      return { left, top, right, bottom };
    }
    case 'time_range': {
      if (!isDraft(value)) return undefined;
      const start = num(value.start_s);
      const end = num(value.end_s);
      return Number.isFinite(start) && Number.isFinite(end) ? { start_s: start, end_s: end } : undefined;
    }
    case 'palette': {
      // Every colour filled in, as typed; the control adds at most max_colors.
      const out = (Array.isArray(value) ? value : []).map(text).filter(c => c !== '');
      return out.length ? out : undefined;
    }
    case 'layout': {
      // Fractions of the canvas: the output's size may not be known yet.
      const out: Draft[] = [];
      for (const d of drafts(value)) {
        const box = boxOf(d);
        if (!box || out.length >= max) continue;
        if (d.kind === 'text') {
          if (text(d.text)) out.push({ kind: 'text', text: text(d.text), box });
        } else if (d.kind === 'object') {
          out.push(text(d.prompt) ? { kind: 'object', prompt: text(d.prompt), box } : { kind: 'object', box });
        }
      }
      return out.length ? out : undefined;
    }
    case 'animation_list': {
      // A clip needs a preset or a motion prompt; one with neither is still
      // a draft. Its name goes as typed, and none when left blank: litegen
      // names an unnamed clip and judges a typed name.
      const out: Draft[] = [];
      for (const d of drafts(value)) {
        const preset = text(d.preset);
        const prompt = text(d.prompt);
        if ((!preset && !prompt) || out.length >= max) continue;
        const clip: Draft = {};
        if (typeof d.name === 'string' && d.name.trim() !== '') clip.name = d.name;
        if (preset) clip.preset = preset;
        if (prompt) clip.prompt = prompt;
        const duration = num(d.duration_s);
        if (Number.isFinite(duration) && duration > 0) clip.duration_s = duration;
        if (typeof d.loop === 'boolean') clip.loop = d.loop;
        if (typeof d.in_place === 'boolean') clip.in_place = d.in_place;
        out.push(clip);
      }
      return out.length ? out : undefined;
    }
    case 'source_model':
    case 'source_video': {
      // A generation's id; or a URL or an upload's id, with the container it holds.
      if (!isDraft(value)) return undefined;
      const type = value.type === 'url' || value.type === 'upload' ? value.type : 'generation';
      const v = text(value.value);
      if (!v) return undefined;
      // The format the select shows: a one-format select never changes, and
      // a URL source without one is refused (source_format_required).
      const format = text(value.format) || stringList(spec.formats)[0];
      return format && type !== 'generation' ? { type, value: v, format } : { type, value: v };
    }
    case 'segmentation_prompts': {
      const types = stringList(spec.types);
      const out: Draft[] = [];
      for (const d of drafts(value)) {
        if (!types.includes(String(d.type)) || out.length >= max) continue;
        if (d.type === 'point') {
          const x = num(d.x);
          const y = num(d.y);
          if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
          const label = num(d.label);
          out.push(Number.isFinite(label) ? { type: 'point', x, y, label } : { type: 'point', x, y });
        } else if (d.type === 'box') {
          const box = boxOf(d);
          if (box) out.push({ type: 'box', ...box });
        } else if (d.type === 'text' && text(d.text)) {
          out.push({ type: 'text', text: text(d.text) });
        }
      }
      return out.length ? out : undefined;
    }
    default:
      return value;
  }
}

// ─── Prompt ──────────────────────────────────────────────────────────────────

/** Whether the model rejects an empty prompt. Absent means required — the
 *  server's own default for `PromptSpec.required`. */
export function promptRequired(schema: ModelSchema | undefined): boolean {
  return schema?.prompt.required !== false;
}

/**
 * What the prompt means to this model: `required`; `optional` (text OR image
 * in, like Rodin); or `unused` — the model takes no prompt at all (TRELLIS,
 * Hunyuan3D v2 generate from the input image alone). The server says so with
 * `prompt.max_length == 0`, and treats a non-empty prompt there as an
 * unsupported param: a 400 in strict mode, dropped in lax. So an `unused`
 * prompt is never sent (see `buildRequestForModel`).
 */
export function promptUsage(schema: ModelSchema | undefined): 'required' | 'optional' | 'unused' {
  if (schema?.prompt.max_length === 0) return 'unused';
  return promptRequired(schema) ? 'required' : 'optional';
}

/** The model's prompt limit in characters, or null for none (or no prompt at all). */
export function promptMaxLength(schema: ModelSchema | undefined): number | null {
  const max = schema?.prompt.max_length;
  return typeof max === 'number' && max > 0 ? max : null;
}

/** A prompt's length as the server counts it: characters (Unicode scalar
 *  values), not UTF-16 code units — an emoji is one, not two. */
export function promptLength(prompt: string): number {
  return [...prompt].length;
}

/** The prompt one model is sent: none at all when it takes no prompt, and
 *  none when blank (the field is optional on the wire). */
export function promptForModel(schema: ModelSchema | undefined, prompt: string): string | undefined {
  if (promptUsage(schema) === 'unused' || prompt.trim() === '') return undefined;
  return prompt;
}

// ─── Reference images ────────────────────────────────────────────────────────

/** Display order: the image-to-3D/image-to-image input first, then views in a
 *  walk around the subject, then anything else alphabetically. */
const ROLE_ORDER = ['init', 'view-front', 'view-left', 'view-back', 'view-right', 'view-top', 'view-bottom'];

function roleRank(role: string): number {
  const i = ROLE_ORDER.indexOf(role);
  return i === -1 ? ROLE_ORDER.length : i;
}

/** Human label for a role key: `init` → "Input image", `view-front` → "Front view". */
export function roleLabel(role: string): string {
  if (role === 'init') return 'Input image';
  if (role.startsWith('view-')) {
    const side = role.slice('view-'.length).replace(/[-_]/g, ' ');
    return `${side.charAt(0).toUpperCase()}${side.slice(1)} view`;
  }
  const words = role.replace(/[-_]/g, ' ');
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** Union of reference-image roles across the selected models (see `MergedRole`). */
export function mergeRefRoles(schemasById: Record<string, ModelSchema>): MergedRole[] {
  const byRole = new Map<string, MergedRole>();
  for (const [modelId, schema] of Object.entries(schemasById)) {
    for (const [role, spec] of Object.entries(schema.ref_inputs?.roles ?? {})) {
      const max = spec.max_count;
      // A required role needs an image whatever its min_count says: the
      // server refuses one sent none.
      const requires = spec.required === true;
      const min = requires ? Math.max(spec.min_count, 1) : 0;
      const entry = byRole.get(role);
      if (!entry) {
        byRole.set(role, {
          role,
          maxCount: max,
          minCount: min,
          models: [modelId],
          requiredBy: requires ? [modelId] : [],
        });
      } else {
        entry.maxCount = Math.min(entry.maxCount, max);
        entry.models.push(modelId);
        if (requires) {
          entry.minCount = Math.max(entry.minCount, min);
          entry.requiredBy.push(modelId);
        }
      }
    }
  }
  return [...byRole.values()].sort((a, b) => roleRank(a.role) - roleRank(b.role) || a.role.localeCompare(b.role));
}

/** The most reference images any one request may carry across the selection. */
export function maxTotalRefs(schemasById: Record<string, ModelSchema>): number | undefined {
  let out: number | undefined;
  for (const schema of Object.values(schemasById)) {
    const t = schema.ref_inputs?.max_total;
    if (typeof t === 'number') out = out == null ? t : Math.min(out, t);
  }
  return out;
}

/** The reference images one model is sent: only roles it declares, each capped
 *  at the model's own per-role and total limits, in the order they were added.
 *  A file still on its way is not among them (see `filesOnTheirWay`). */
export function refsForModel(schema: ModelSchema | undefined, refs: RefEntry[]): ReferenceImage[] {
  const ri = schema?.ref_inputs;
  if (!ri) return [];
  const perRole = new Map<string, number>();
  const out: ReferenceImage[] = [];
  for (const r of refs) {
    const spec = ri.roles[r.role];
    if (!spec || !r.value) continue;
    const n = perRole.get(r.role) ?? 0;
    if (n >= spec.max_count) continue;
    if (out.length >= ri.max_total) break;
    perRole.set(r.role, n + 1);
    const ref: ReferenceImage = { type: r.type, value: r.value, role: r.role };
    // Only a keyframe is pinned in time (3D doc §5); a blank time is spread
    // by the model's own keyframe_timing.
    const t = r.role === 'keyframe' && r.time_s?.trim() ? Number(r.time_s) : NaN;
    if (Number.isFinite(t)) ref.time_s = t;
    out.push(ref);
  }
  return out;
}

// ─── Files of this computer ──────────────────────────────────────────────────

type Inputs = Pick<SharedFormState, 'refs' | 'params'>;

/** The uploads a form holds, as an image role or as a source clip or mesh. */
function uploadsIn({ refs, params }: Inputs): Array<{ value: string; name: string }> {
  return [...refs, ...Object.values(params).filter(isDraft)]
    .filter(x => x.type === 'upload')
    .map(x => ({ value: text(x.value), name: text(x.name) }));
}

/** The files picked but not all sent yet: a run made now would go without them, and be billed all the same. */
export function filesOnTheirWay(form: Inputs): string[] {
  return uploadsIn(form).filter(u => u.name && !u.value).map(u => u.name);
}

/** The names of a form's files, by upload id: a request names them by id alone. */
export function fileNames(form: Inputs): Record<string, string> {
  return Object.fromEntries(uploadsIn(form).filter(u => u.name && u.value).map(u => [u.value, u.name]));
}

// ─── Provider passthrough (`extra`) ──────────────────────────────────────────

/** Union of `extra_allowlist` keys across the selected models, each with the
 *  vendor's type for it (`extra_params`) where a model gives one. */
export function mergeExtras(schemasById: Record<string, ModelSchema>): MergedExtra[] {
  const byKey = new Map<string, MergedExtra>();
  for (const [modelId, schema] of Object.entries(schemasById)) {
    const typed = specsOf(schema.extra_params);
    for (const key of schema.extra_allowlist ?? []) {
      const entry = byKey.get(key) ?? { key, models: [] };
      entry.models.push(modelId);
      if (!entry.spec && typed[key]) entry.spec = typed[key] as unknown as ParamSpec;
      byKey.set(key, entry);
    }
  }
  return [...byKey.values()].sort((a, b) => a.key.localeCompare(b.key));
}

/**
 * A passthrough value as typed: JSON when it parses (`512`, `true`,
 * `{"a":1}`, `"512"` for a string that looks like a number), the raw text
 * otherwise, so `high` needs no quotes. Blank is "not set".
 */
export function parseExtraValue(raw: string): unknown {
  const t = raw.trim();
  if (t === '') return undefined;
  try {
    return JSON.parse(t);
  } catch {
    return t;
  }
}

/**
 * A passthrough value as one model is sent it. A key the catalog types
 * (`extra_params`) goes as that type, since the server checks it like a param
 * and refuses another (`param_invalid`): a `string` as its text (fal FLUX's
 * `safety_tolerance` "2" is not the number 2), a number, a flag, a list. An
 * untyped key goes as `parseExtraValue` reads it. Blank is "not set".
 */
export function extraValue(spec: AnySpec | undefined, raw: string): unknown {
  const t = raw.trim();
  if (t === '') return undefined;
  const parsed = parseExtraValue(t);
  switch (spec?.kind) {
    // A JSON string (`"512"`, how history keeps text that looks like a number) is its text.
    case 'string': return typeof parsed === 'string' ? parsed : t;
    case 'int':
    case 'float': return Number.isFinite(Number(t)) ? Number(t) : t;
    case 'bool': return t === 'true' ? true : t === 'false' ? false : t;
    case 'string_array': return Array.isArray(parsed) ? parsed : t.split(',').map(s => s.trim()).filter(Boolean);
    default: return parsed;
  }
}

/** The `extra` object one model is sent: only its allowlisted keys, each as
 *  its type (`extraValue`), blanks omitted. Undefined when nothing applies, so
 *  the field stays off the wire. */
export function extraForModel(
  schema: ModelSchema | undefined,
  extra: Record<string, string>,
): Record<string, unknown> | undefined {
  const allowed = new Set(schema?.extra_allowlist);
  const typed = specsOf(schema?.extra_params);
  const out: Record<string, unknown> = {};
  for (const [key, raw] of Object.entries(extra)) {
    if (!allowed.has(key)) continue;
    const v = extraValue(typed[key], raw);
    if (v !== undefined) out[key] = v;
  }
  return Object.keys(out).length ? out : undefined;
}

// ─── Request building ────────────────────────────────────────────────────────

/** Build the request for one model of a Compare run: the shared values,
 *  minus the params the model doesn't declare, narrowed to what it lists. */
export function buildRequestForModel(
  modelId: string,
  schema: ModelSchema,
  shared: SharedFormState,
): ImageGenerationRequest {
  const params = schema.params ?? {};
  const body: Record<string, unknown> = { model: modelId };
  // One shared prompt box, but a model that takes no prompt is never sent it:
  // in strict mode that is a 400, which would sink its tile in a mixed run.
  const prompt = promptForModel(schema, shared.prompt);
  if (prompt !== undefined) body.prompt = prompt;
  body.strict = shared.strict;
  // No `n`: litegen returns one image per request and refuses more (L13), so
  // Compare mode makes N images as N requests (`fanOutJobs`).
  if (shared.seed !== '' && 'seed' in params) body.seed = Number(shared.seed);
  return { ...body, ...schemaInputs(schema, shared, { compare: true }) } as unknown as ImageGenerationRequest;
}

/**
 * The schema-driven half of a request — the params the user set, the
 * reference images and the passthrough `extra` — narrowed to what this one
 * model declares. Single Mode adds it to the fields it has dedicated controls
 * for; Compare Mode builds every request from it (`compare`: see `clampToSpec`).
 */
export function schemaInputs(
  schema: ModelSchema | undefined,
  shared: Pick<SharedFormState, 'params'> & Partial<Pick<SharedFormState, 'refs' | 'extra'>>,
  opts: { compare?: boolean } = {},
): Record<string, unknown> {
  const params = paramsOf(schema);
  const body: Record<string, unknown> = {};
  for (const [name, value] of Object.entries(shared.params)) {
    if (!(name in params)) continue;          // drop params this model doesn't support
    if (value === '' || value == null) continue;
    let v: unknown = value;
    if ((params[name].kind === 'int' || params[name].kind === 'float') && typeof value === 'string') {
      v = Number(value);
      if (!Number.isFinite(v)) continue;
    }
    if (STRUCTURED.has(params[name].kind)) {
      v = wireValue(params[name], v);
      if (v === undefined) continue;          // still being filled in
    }
    v = clampToSpec(params[name], v, opts);
    if (v === undefined) continue;            // not one this model lists (Compare)
    // An empty set means "unset", not "no formats": the API rejects an
    // explicitly empty list, and omitting the field is what makes the model's
    // own default apply. Narrowing above can empty it out for a model whose
    // declared set does not overlap the shared selection.
    if (Array.isArray(v) && v.length === 0) continue;
    body[name] = v;
  }
  const refs = refsForModel(schema, shared.refs ?? []);
  if (refs.length) body.reference_images = refs;
  const extra = extraForModel(schema, shared.extra ?? {});
  if (extra) body.extra = extra;
  return body;
}

/** The most images of one model that a Compare run makes. */
export const MAX_IMAGES = 4;

/**
 * The calls one Compare run makes, one tile each: N one-image requests per
 * image model (litegen returns one image per request), one job per video or 3D
 * model. N is one to `MAX_IMAGES`, whatever was typed: each image is billed.
 */
export function fanOutJobs<T extends { modelId: string; mediaType: MediaKind; request: object; seedMax?: number }>(
  requests: T[],
  imagesPerModel: number,
): Array<T & { index: number; key: string }> {
  const n = Math.min(MAX_IMAGES, Math.max(1, Math.floor(imagesPerModel) || 1));
  return requests.flatMap(r => {
    const one = { ...(r.request as Record<string, unknown>) };
    delete one.n;
    const count = r.mediaType === 'image' ? n : 1;
    return Array.from({ length: count }, (_, index) => ({
      ...r,
      request: seededCopy(one, index, r.seedMax) as T['request'],
      index,
      key: `${r.modelId}#${index}`,
    }));
  });
}

/** The highest seed a model takes, when its schema bounds it. */
export function seedMaxOf(schema: ModelSchema | undefined): number | undefined {
  const max = (paramsOf(schema).seed as { max?: unknown } | undefined)?.max;
  return typeof max === 'number' ? max : undefined;
}

/** Copy `index` of a fixed-seed request takes seed + index, wrapped into the
 *  model's range (`seedMax`): N copies of one seed would be one image billed
 *  N times. A request with no seed is left to vary on its own. */
function seededCopy(req: Record<string, unknown>, index: number, seedMax?: number): Record<string, unknown> {
  const seed = req.seed;
  if (index === 0 || typeof seed !== 'number' || !Number.isInteger(seed)) return req;
  const next = seedMax != null && seedMax >= 0 ? (seed + index) % (seedMax + 1) : seed + index;
  return { ...req, seed: next };
}

// ─── Restoring a stored request (Playground history) ─────────────────────────

/** Request fields that are not schema params: the base request, plus the
 *  image family's fixed fields. */
const NON_PARAM_FIELDS = new Set([
  'model', 'prompt', 'negative_prompt', 'seed', 'size', 'n', 'strict',
  'reference_images', 'extra', 'metadata', 'response_format',
]);

/** A stored value as the draft its control edits: a layout item's wire form
 *  `{kind, text, box: {x, y, w, h}}` is the draft `{kind, text, x, y, w, h}`
 *  (`boxOf` reads the box flat). Other values are their own drafts. */
function draftOfStored(v: unknown): unknown {
  if (!Array.isArray(v)) return v;
  return v.map(item => {
    if (!isDraft(item) || !isDraft(item.box)) return item;
    const { box, ...rest } = item;
    return { ...rest, ...box };
  });
}

/** The schema params a stored request body set, ready for `SharedFormState.params`, an upload with its file's name (`names`, by id) where it is known. */
export function paramsFromBody(body: Record<string, unknown>, names: Record<string, string> = {}): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(body)) {
    if (NON_PARAM_FIELDS.has(k) || v == null) continue;
    const name = isDraft(v) && v.type === 'upload' ? names[text(v.value)] : undefined;
    out[k] = name ? { ...(v as Draft), name } : draftOfStored(v);
  }
  return out;
}

/** A stored body's reference images as picker entries, an upload with its file's name (`names`, by id) where it is known. */
export function refsFromBody(body: Record<string, unknown>, names: Record<string, string> = {}): RefEntry[] {
  const refs = Array.isArray(body.reference_images) ? body.reference_images : [];
  return refs.flatMap((r, i) => {
    const ref = r as { type?: unknown; value?: unknown; role?: unknown; time_s?: unknown } | null;
    if ((ref?.type !== 'url' && ref?.type !== 'upload' && ref?.type !== 'generation') || typeof ref.value !== 'string' || typeof ref.role !== 'string') return [];
    const entry: RefEntry = { id: `restored-${i}`, role: ref.role, type: ref.type, value: ref.value };
    if (names[ref.value]) entry.name = names[ref.value];
    // A keyframe's time, as the picker's field holds it (text as typed).
    if (typeof ref.time_s === 'number') entry.time_s = String(ref.time_s);
    return [entry];
  });
}

/** A passthrough value back to the text that `parseExtraValue` turns into it:
 *  a string that would re-parse as JSON (`"512"`) keeps its quotes. */
export function extraToRaw(value: unknown): string {
  if (typeof value === 'string') return parseExtraValue(value) === value ? value : JSON.stringify(value);
  return JSON.stringify(value);
}

/** A stored body's `extra` as the picker's raw text per key. */
export function extraFromBody(body: Record<string, unknown>): Record<string, string> {
  const extra = body.extra;
  if (typeof extra !== 'object' || extra === null || Array.isArray(extra)) return {};
  return Object.fromEntries(Object.entries(extra).map(([k, v]) => [k, extraToRaw(v)]));
}

/** The model's vendor API reference (`docs_url`), when it is a real https link. */
export function docsUrlOf(schema: ModelSchema | undefined): string | null {
  const url = schema?.docs_url;
  if (!url) return null;
  try {
    return new URL(url).protocol === 'https:' ? url : null;
  } catch {
    return null;
  }
}
