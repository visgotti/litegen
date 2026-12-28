/**
 * Tiny, dependency-free OpenAPI 3.1 reader used by the in-page REST reference.
 *
 * We deliberately avoid pulling in a heavy spec library (or a third-party doc
 * widget like Redoc): the renderer only needs a normalized, render-ready view
 * of the spec, so this module flattens `$ref`/`allOf`, derives human type
 * labels, and synthesizes request/response examples. Everything here is pure —
 * the component memoizes `buildApiModel(spec)` once at module/render time.
 */

/** The subset of JSON Schema we actually read. OpenAPI 3.1 schemas are a JSON
 *  Schema dialect, so nullability shows up as `type: ['string', 'null']`. */
export interface JsonSchema {
  $ref?: string;
  type?: string | string[];
  format?: string;
  title?: string;
  description?: string;
  enum?: unknown[];
  const?: unknown;
  default?: unknown;
  example?: unknown;
  examples?: unknown[];
  properties?: Record<string, JsonSchema>;
  required?: string[];
  items?: JsonSchema;
  allOf?: JsonSchema[];
  oneOf?: JsonSchema[];
  anyOf?: JsonSchema[];
  additionalProperties?: boolean | JsonSchema;
  nullable?: boolean;
  minimum?: number;
  maximum?: number;
  minLength?: number;
  maxLength?: number;
  minItems?: number;
  maxItems?: number;
  pattern?: string;
}

interface ParameterObject {
  $ref?: string;
  name?: string;
  in?: 'path' | 'query' | 'header' | 'cookie';
  required?: boolean;
  description?: string;
  schema?: JsonSchema;
}

interface MediaType {
  schema?: JsonSchema;
}

interface OperationObject {
  tags?: string[];
  summary?: string;
  description?: string;
  operationId?: string;
  deprecated?: boolean;
  /** The ways in, one of which has to be given; none for a route that is open to all. */
  security?: Record<string, string[]>[];
  parameters?: ParameterObject[];
  requestBody?: { description?: string; required?: boolean; content?: Record<string, MediaType> };
  responses?: Record<string, { description?: string; content?: Record<string, MediaType> }>;
}

type PathItem = { parameters?: ParameterObject[] } & Record<string, unknown>;

export interface OpenApiSpec {
  openapi?: string;
  info?: { title?: string; version?: string; description?: string; license?: { name?: string } };
  tags?: { name: string; description?: string }[];
  /** For the operations that say nothing of their own. */
  security?: Record<string, string[]>[];
  paths?: Record<string, PathItem>;
  components?: { schemas?: Record<string, JsonSchema>; parameters?: Record<string, ParameterObject> };
}

/* ── Render-ready model ──────────────────────────────────────────────────── */

export type HttpMethod = 'get' | 'post' | 'put' | 'patch' | 'delete' | 'head' | 'options';

export interface Field {
  name: string;
  required: boolean;
  /** Human-readable type, e.g. `string`, `RefRole[]`, `string | null`. */
  type: string;
  description?: string;
  enumValues?: string[];
  /** Compact constraint string, e.g. `≥ 0`, `1–64 chars`. */
  constraint?: string;
  default?: string;
  /** Nested object / array-of-object fields, depth-capped. */
  fields?: Field[];
}

/** A parameter, which is a field that is sent outside the body: `in` says where. */
export interface Param extends Field {
  in: string;
}

export interface ResponseView {
  status: string;
  description?: string;
  fields?: Field[];
  /** A pretty-printed JSON example, when a schema is present. */
  example?: string;
  schemaName?: string;
}

export interface Endpoint {
  id: string;
  method: HttpMethod;
  path: string;
  /** What it does, in a sentence: the first of the operation's text, without the `METHOD /path — ` before it. */
  title: string;
  /** The rest of that text, its marks as they stand (`markup.ts` reads them). */
  text?: string;
  deprecated: boolean;
  /** What it asks of the caller: an API key; the master key, or a person's sign-in; that sign-in alone; or nothing. */
  auth: 'key' | 'master' | 'session' | 'none';
  params: Param[];
  /** Flattened request-body fields (application/json), if any. */
  bodyFields?: Field[];
  bodySchemaName?: string;
  bodyRequired: boolean;
  /** A curl invocation to run once the ids in its path are filled in. */
  curl: string;
  responses: ResponseView[];
}

export interface TagGroup {
  name: string;
  description?: string;
  endpoints: Endpoint[];
}

export interface ApiModel {
  title: string;
  version: string;
  description?: string;
  license?: string;
  groups: TagGroup[];
  count: number;
}

const METHOD_ORDER: HttpMethod[] = ['get', 'post', 'put', 'patch', 'delete', 'head', 'options'];
const MAX_DEPTH = 4;
/** curl base — mirrors the placeholder host used across the SDK snippets. */
const CURL_BASE = 'https://your-litegen-host';

/* ── $ref + composition resolution ──────────────────────────────────────── */

function refName(ref: string): string {
  return ref.slice(ref.lastIndexOf('/') + 1);
}

function lookupSchema(ref: string, spec: OpenApiSpec): JsonSchema | undefined {
  if (!ref.startsWith('#/components/schemas/')) return undefined;
  return spec.components?.schemas?.[refName(ref)];
}

function lookupParam(ref: string, spec: OpenApiSpec): ParameterObject | undefined {
  if (!ref.startsWith('#/components/parameters/')) return undefined;
  return spec.components?.parameters?.[refName(ref)];
}

/** Follow a single `$ref` hop. Returns the schema plus its component name (used
 *  as a type label) when the ref pointed at `#/components/schemas/*`. */
function resolve(schema: JsonSchema, spec: OpenApiSpec): { schema: JsonSchema; name?: string } {
  let name: string | undefined;
  let current = schema;
  // Chase chains of $ref defensively (rare, but cheap to support).
  for (let i = 0; current.$ref && i < 8; i++) {
    name = refName(current.$ref);
    const next = lookupSchema(current.$ref, spec);
    if (!next) break;
    current = next;
  }
  return { schema: current, name };
}

/** Drop the JSON-Schema `null` member; report whether it was present. */
function splitNullable(type: string | string[] | undefined): { types: string[]; nullable: boolean } {
  if (type === undefined) return { types: [], nullable: false };
  const arr = Array.isArray(type) ? type : [type];
  const nullable = arr.includes('null');
  return { types: arr.filter((t) => t !== 'null'), nullable };
}

/** What the document writes as "null, or this": this. Any other schema as it is. */
function whenGiven(schema: JsonSchema): JsonSchema {
  const variants = (schema.oneOf ?? schema.anyOf)?.filter((variant) => variant.type !== 'null');
  return variants?.length === 1 ? variants[0] : schema;
}

/** Each kind of value a schema takes, by the name a person reads. */
function kindsOf(raw: JsonSchema, spec: OpenApiSpec): string[] {
  const { schema, name } = resolve(raw, spec);
  if (schema.allOf?.length || schema.properties || schema.type === 'object') return [name ?? 'object'];
  const variants = schema.oneOf ?? schema.anyOf;
  if (variants?.length) return variants.flatMap((variant) => kindsOf(variant, spec));
  const kinds = [schema.type ?? (schema.enum ? 'enum' : 'any')].flat();
  return kinds.map((kind) => {
    if (kind !== 'array' || !schema.items) return kind;
    const items = typeLabel(schema.items, spec);
    return items.includes(' | ') ? `(${items})[]` : `${items}[]`;
  });
}

/** Human-readable type label for a schema: each kind it may be, once, and `null` last. */
export function typeLabel(raw: JsonSchema, spec: OpenApiSpec): string {
  const kinds = new Set(kindsOf(raw, spec));
  const nullable = kinds.delete('null');
  return [...kinds, ...(nullable ? ['null'] : [])].join(' | ');
}

function constraintOf(s: JsonSchema): string | undefined {
  const parts: string[] = [];
  if (s.minimum !== undefined && s.maximum !== undefined) parts.push(`${s.minimum}–${s.maximum}`);
  else if (s.minimum !== undefined) parts.push(`≥ ${s.minimum}`);
  else if (s.maximum !== undefined) parts.push(`≤ ${s.maximum}`);
  if (s.minLength !== undefined && s.maxLength !== undefined) parts.push(`${s.minLength}–${s.maxLength} chars`);
  else if (s.maxLength !== undefined) parts.push(`≤ ${s.maxLength} chars`);
  else if (s.minLength !== undefined) parts.push(`≥ ${s.minLength} chars`);
  if (s.format) parts.push(s.format);
  return parts.length ? parts.join(' · ') : undefined;
}

/** The values a schema allows, where it allows only some: its own, a type's it refers to, one variant's, or those of a list's items. */
function valuesOf(raw: JsonSchema, spec: OpenApiSpec): string[] | undefined {
  const { schema } = resolve(raw, spec);
  const values = schema.enum
    ? schema.enum.filter((v) => v !== null).map((v) => (typeof v === 'string' ? v : JSON.stringify(v)))
    : [...(schema.oneOf ?? schema.anyOf ?? []), ...(schema.items ? [schema.items] : [])].flatMap((inner) => valuesOf(inner, spec) ?? []);
  return values.length ? [...new Set(values)] : undefined;
}

/** Merge `allOf` members + own properties into a single property bag. */
function collectProperties(
  raw: JsonSchema,
  spec: OpenApiSpec,
): { properties: Record<string, JsonSchema>; required: Set<string> } {
  const properties: Record<string, JsonSchema> = {};
  const required = new Set<string>();
  const absorb = (schema: JsonSchema) => {
    const { schema: r } = resolve(schema, spec);
    for (const part of r.allOf ?? []) absorb(part);
    if (r.properties) Object.assign(properties, r.properties);
    for (const req of r.required ?? []) required.add(req);
  };
  absorb(raw);
  return { properties, required };
}

/** Flatten a schema into render-ready {@link Field}s (recursing into nested
 *  objects / arrays of objects up to {@link MAX_DEPTH}). What has to be sent comes
 *  first, then those of `usual`, in its order, then the others by their names. */
export function flattenFields(raw: JsonSchema, spec: OpenApiSpec, depth = 0, usual: string[] = []): Field[] {
  if (depth >= MAX_DEPTH) return [];
  const { schema } = resolve(raw, spec);
  const { properties, required } = collectProperties(schema, spec);
  const all = Object.keys(properties).sort();
  if (all.length === 0) return [];
  const needed = (list: string[]) => list.filter((name) => required.has(name));
  const names = [...new Set([...needed(usual), ...needed(all), ...usual, ...all])].filter((name) => name in properties);

  return names.map((name) => {
    const { field, inside } = fieldOf(name, required.has(name), properties[name], spec);
    const children = inside ? flattenFields(inside, spec, depth + 1) : [];
    return children.length ? { ...field, fields: children } : field;
  });
}

/** What there is to say of a field or a parameter, and the object that is in it, or in each item of it. */
function fieldOf(name: string, required: boolean, raw: JsonSchema, spec: OpenApiSpec): { field: Field; inside?: JsonSchema } {
  const { schema: outer } = resolve(raw, spec);
  const { schema: given } = resolve(whenGiven(outer), spec);
  const standard = outer.default ?? given.default;
  const field: Field = {
    name,
    required,
    type: typeLabel(raw, spec),
    // Its own words before those of its type, which say what every such field is.
    description: raw.description ?? outer.description ?? given.description,
    enumValues: valuesOf(raw, spec),
    constraint: constraintOf(given),
    default: standard === undefined ? undefined : JSON.stringify(standard),
  };
  const items = given.items && splitNullable(given.type).types.includes('array') ? resolve(given.items, spec).schema : given;
  return { field, ...(items.properties || items.allOf ? { inside: items } : {}) };
}

/* ── Example synthesis ──────────────────────────────────────────────────── */

function exampleForPrimitive(s: JsonSchema): unknown {
  if (s.example !== undefined) return s.example;
  if (s.default !== undefined) return s.default;
  if (s.enum?.length) return s.enum[0];
  if (s.const !== undefined) return s.const;
  const { types } = splitNullable(s.type);
  const t = types[0];
  switch (t) {
    case 'integer':
    case 'number':
      return 0;
    case 'boolean':
      return true;
    case 'string':
      if (s.format === 'date-time') return '2026-01-01T00:00:00Z';
      if (s.format === 'uuid') return '00000000-0000-0000-0000-000000000000';
      if (s.format === 'email') return 'user@example.com';
      if (s.format === 'uri' || s.format === 'url') return 'https://…';
      return 'string';
    default:
      return null;
  }
}

/** Build a representative JS value for a schema (depth- and cycle-guarded). */
export function buildExample(raw: JsonSchema, spec: OpenApiSpec, depth = 0, seen = new Set<string>()): unknown {
  const { schema, name } = resolve(raw, spec);
  if (schema.example !== undefined) return schema.example;
  if (name && seen.has(name)) return {};
  if (name) seen = new Set(seen).add(name);
  if (depth >= MAX_DEPTH) return schema.properties || schema.allOf ? {} : exampleForPrimitive(schema);

  const variants = schema.oneOf ?? schema.anyOf;
  if (variants?.length) return buildExample(variants[0], spec, depth, seen);

  const { properties } = collectProperties(schema, spec);
  if (Object.keys(properties).length) {
    const out: Record<string, unknown> = {};
    for (const [key, prop] of Object.entries(properties)) {
      out[key] = buildExample(prop, spec, depth + 1, seen);
    }
    return out;
  }

  const { types } = splitNullable(schema.type);
  if (types.includes('array')) {
    return schema.items ? [buildExample(schema.items, spec, depth + 1, seen)] : [];
  }
  return exampleForPrimitive(schema);
}

/* ── curl ───────────────────────────────────────────────────────────────── */

/** Where an operation's own text shows a command: "Live: `curl …`". */
const SHOWN = /[ \t]*Live: `(curl [^`]+)`\.?/;

/** The variable that a command reads its key from. */
const KEY_IN = { key: '$LITEGEN_API_KEY', master: '$LITEGEN__MASTER_KEY' };

/** That command, on the page's host and with the key its route takes, an option a line. */
function shownCurl(op: OperationObject, key: string): string | undefined {
  return SHOWN.exec(`${op.summary ?? ''}\n${op.description ?? ''}`)?.[1]
    .replace(/http:\/\/localhost:4000/g, CURL_BASE)
    .replace(/sk_live_\.\.\./g, () => key)
    .replace(/(?<!^curl) (?=(?:-H|-d|-o|-T|--data-binary) )/g, ' \\\n  ');
}

function authOf(op: OperationObject, spec: OpenApiSpec): Endpoint['auth'] {
  const ways = (op.security ?? spec.security ?? []).map((way) => Object.keys(way));
  if (ways.length === 0) return 'none';
  if (ways.every((way) => way.includes('session'))) return 'session';
  return ways.some((way) => way.includes('master_key')) && !ways.some((way) => way.includes('api_key')) ? 'master' : 'key';
}

const FORM = 'multipart/form-data';

/** What has to be in a form, each field for whoever sends it to fill in: `@` before a file's name. */
function formExample(raw: JsonSchema, spec: OpenApiSpec): Record<string, string> {
  const { properties, required } = collectProperties(raw, spec);
  const isFile = (s: JsonSchema): boolean => s.format === 'binary' || (s.items !== undefined && isFile(resolve(s.items, spec).schema));
  return Object.fromEntries(Object.keys(properties).filter((name) => required.has(name)).map((name) => [name, isFile(resolve(properties[name], spec).schema) ? '@<file>' : `<${name}>`]));
}

function curlFor(method: HttpMethod, path: string, params: Param[], auth: Endpoint['auth'], body?: { type: string; example: unknown }): string {
  const query = params.filter((p) => p.in === 'query' && p.required).map((p) => `${p.name}=<${p.name}>`).join('&');
  const url = `${CURL_BASE}${path}${query && `?${query}`}`;
  const options = [`curl -X ${method.toUpperCase()} "${url}"`];
  if (auth === 'key' || auth === 'master') options.push(`-H "Authorization: Bearer ${KEY_IN[auth]}"`);
  if (auth === 'session') {
    options.push('-b "litegen_session=$LITEGEN_SESSION"');
    if (method !== 'get') options.push('-H "X-CSRF-Token: $CSRF_TOKEN"');
  }
  if (body?.type === FORM) {
    // No Content-Type: curl writes a form's itself, with its boundary.
    options.push(...Object.entries(body.example as Record<string, string>).map(([name, value]) => `-F "${name}=${value}"`));
    return options.join(' \\\n  ');
  }
  if (body) options.push(`-H "Content-Type: ${body.type}"`);
  if (body?.type === 'application/json') {
    options.push(`-d '${JSON.stringify(body.example, null, 2).replace(/\n/g, '\n  ')}'`);
  } else if (body) {
    options.push('--data-binary @<file>');
  }
  return options.join(' \\\n  ');
}

/* ── Top-level assembly ─────────────────────────────────────────────────── */

const SUMMARY_PREFIX = /^(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS)\s+\/\S*\s*[—–-]\s*/i;

/** The end of a sentence that another follows. */
const SENTENCE_END = /[.:](?=\s+[A-Z`"(])/;

/**
 * An operation's text as a title and what comes after it. The document has a
 * handler's first paragraph as the summary, however long it is, and the others as
 * the description. The command it may show is left out: the example is that command.
 */
function titleAndText(op: OperationObject, method: HttpMethod, path: string): { title: string; text?: string } {
  const summary = (op.summary ?? '').replace(SUMMARY_PREFIX, '').replace(SHOWN, '').trim();
  const end = SENTENCE_END.exec(summary)?.index ?? summary.length;
  const title = summary.slice(0, end).replace(/\s*\n\s*/g, ' ').replace(/\.$/, '').replace(/^\p{Ll}/u, (letter) => letter.toUpperCase());
  const text = [summary.slice(end + 1), (op.description ?? '').replace(SHOWN, '')].map((part) => part.trim()).filter(Boolean).join('\n\n');
  return { title: title || `${method.toUpperCase()} ${path}`, ...(text ? { text } : {}) };
}

function jsonMedia(content: Record<string, MediaType> | undefined): MediaType | undefined {
  if (!content) return undefined;
  return content['application/json'] ?? content[Object.keys(content)[0]];
}

function buildParams(
  pathItem: PathItem,
  op: OperationObject,
  spec: OpenApiSpec,
): Param[] {
  const raw = [...(pathItem.parameters ?? []), ...(op.parameters ?? [])];
  return raw
    .map((p) => (p.$ref ? lookupParam(p.$ref, spec) ?? p : p))
    .filter((p): p is ParameterObject => Boolean(p?.name && p.in !== 'cookie'))
    .map((p) => {
      const { field } = fieldOf(p.name!, Boolean(p.required) || p.in === 'path', p.schema ?? {}, spec);
      return { ...field, description: p.description ?? field.description, in: p.in ?? 'query' };
    });
}

function buildResponses(op: OperationObject, spec: OpenApiSpec): ResponseView[] {
  const responses = op.responses ?? {};
  return Object.keys(responses)
    .sort((a, b) => Number(a) - Number(b))
    .map((status) => {
      const r = responses[status];
      const media = jsonMedia(r.content);
      const view: ResponseView = { status, description: r.description };
      if (media?.schema) {
        const { name } = resolve(media.schema, spec);
        view.schemaName = name;
        const fields = flattenFields(media.schema, spec);
        if (fields.length) view.fields = fields;
        // Only synthesize example bodies for success responses to keep the UI calm.
        if (status.startsWith('2')) view.example = JSON.stringify(buildExample(media.schema, spec), null, 2);
      }
      return view;
    });
}

/**
 * Normalize a raw OpenAPI document into the render-ready {@link ApiModel}.
 * `examples`: what a command sends for a request schema the document gives no
 * example of, by its name.
 */
export function buildApiModel(spec: OpenApiSpec, examples: Record<string, unknown> = {}): ApiModel {
  const tagMeta = new Map((spec.tags ?? []).map((t) => [t.name, t.description]));
  const tagOrder = (spec.tags ?? []).map((t) => t.name);
  const buckets = new Map<string, Endpoint[]>();
  let count = 0;

  for (const [path, item] of Object.entries(spec.paths ?? {})) {
    for (const method of METHOD_ORDER) {
      const op = item[method] as OperationObject | undefined;
      if (!op || typeof op !== 'object') continue;
      count++;

      const bodyTypes = Object.keys(op.requestBody?.content ?? {});
      const bodyType = bodyTypes.find((type) => type === 'application/json') ?? bodyTypes[0];
      const bodyMedia = jsonMedia(op.requestBody?.content);
      let bodyFields: Field[] | undefined;
      let bodySchemaName: string | undefined;
      let bodyExample: unknown;
      if (bodyMedia?.schema) {
        const given = whenGiven(bodyMedia.schema);
        const { schema, name } = resolve(given, spec);
        bodySchemaName = name;
        bodyExample = schema.example ?? (name && examples[name]) ?? (bodyType === FORM ? formExample(given, spec) : buildExample(given, spec));
        const usual = bodyExample && typeof bodyExample === 'object' ? Object.keys(bodyExample) : [];
        const fields = flattenFields(given, spec, 0, usual);
        if (fields.length) bodyFields = fields;
      }
      const params = buildParams(item, op, spec);
      const auth = authOf(op, spec);
      const signed = auth === 'key' || auth === 'master';
      const shown = shownCurl(op, signed ? KEY_IN[auth] : '');

      const endpoint: Endpoint = {
        id: op.operationId ?? `${method}-${path}`.replace(/[^\w]+/g, '-').replace(/^-|-$/g, ''),
        method,
        path,
        ...titleAndText(op, method, path),
        deprecated: Boolean(op.deprecated),
        auth,
        params,
        bodyFields,
        bodySchemaName,
        bodyRequired: Boolean(op.requestBody?.required),
        // One that says a key where none is taken is no example.
        curl: shown && (signed || !shown.includes('Authorization')) ? shown : curlFor(method, path, params, auth, bodyType ? { type: bodyType, example: bodyExample } : undefined),
        responses: buildResponses(op, spec),
      };

      const tag = op.tags?.[0] ?? 'Other';
      const arr = buckets.get(tag) ?? [];
      arr.push(endpoint);
      buckets.set(tag, arr);
    }
  }

  // Order groups by the spec's declared tag order, with any extras appended.
  const orderedNames = [
    ...tagOrder.filter((t) => buckets.has(t)),
    ...[...buckets.keys()].filter((t) => !tagOrder.includes(t)),
  ];
  const groups: TagGroup[] = orderedNames.map((name) => ({
    name,
    description: tagMeta.get(name),
    endpoints: buckets.get(name)!,
  }));

  return {
    title: spec.info?.title ?? 'API',
    version: spec.info?.version ?? '',
    description: spec.info?.description,
    license: spec.info?.license?.name,
    groups,
    count,
  };
}
