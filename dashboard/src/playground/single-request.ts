// The request Single mode sends, from its form. Free of React, so it is
// unit-tested.
import type { ParamSpec } from '@litegen/sdk';
import { wireValue } from './params';
import type { RunKind } from './run';
import type { MediaKind, MergedRole, RefEntry } from './types';

export interface FormState {
  model: string;
  prompt: string;
  negativePrompt: string;
  seed: string;
  size: string;
  strict: boolean;
}

/** The image a segmentation run selects in: one, with no role of its own in
 *  the schema (the request's `image` field), so the form offers it here. */
const SEGMENT_IMAGE_ROLE = 'image';

export function segmentImageRole(modelId: string): MergedRole {
  return { role: SEGMENT_IMAGE_ROLE, maxCount: 1, minCount: 1, models: [modelId], requiredBy: [modelId], inline: true };
}

/** A segmentation request — `model`, the `image` and its `prompts` — or the
 *  reasons it cannot be sent yet. */
export function buildSegmentationBody(
  modelId: string,
  promptsSpec: ParamSpec | undefined,
  shared: { params: Record<string, unknown>; refs: RefEntry[] },
): { body: Record<string, unknown>; problems: string[] } {
  const ref = shared.refs.find(r => r.role === SEGMENT_IMAGE_ROLE);
  // "The image: base64, or a `data:` URI" — the endpoint fetches no URL.
  const image = ref?.type === 'base64' ? ref.value : undefined;
  const prompts = promptsSpec ? wireValue(promptsSpec as unknown as { kind: string }, shared.params.prompts) : undefined;
  const problems: string[] = [];
  if (ref && !image) problems.push('segments an uploaded image, not a URL');
  else if (!image) problems.push('needs an image to segment');
  // Only what is missing: which prompts go together is the server's to say,
  // and the submit says it (segmentation has no quote route to ask first).
  if (!(Array.isArray(prompts) && prompts.length)) problems.push('needs a point, box or text prompt');
  return { body: { model: modelId, image, prompts }, problems };
}

/**
 * Build the request body for one generation, sending only the fields the
 * selected media type actually accepts.
 *
 * `size` goes to an image model only: a video or 3D request has no such
 * field, so strict mode refuses it (`param_unsupported`) and `strict: false`
 * drops it and names it in `X-Litegen-Dropped-Params`. The form disables the
 * Size control for anything but an image model for the same reason. `n` is
 * never sent: a request makes one image, video or mesh, and the server
 * refuses more (L13).
 *
 * `negative_prompt` and `seed` go only to a model whose schema (`declared`,
 * its params) lists them: in strict mode either one is otherwise a 400, and a
 * value left over from the previously selected model is the usual way to send
 * one. No 3D model takes a negative prompt. Without a schema (`declared`
 * undefined) they stay as entered, and the page sends nothing yet.
 */
export function buildGenerationBody(
  form: FormState,
  mediaType: MediaKind,
  prompt: 'required' | 'optional' | 'unused' = 'required',
  declared?: Record<string, unknown>,
): Record<string, unknown> {
  const body: Record<string, unknown> = { model: form.model };
  // A model that takes no prompt (`prompt.max_length == 0`) must not be sent
  // one — strict mode rejects it — even if one is left over from the model
  // selected before. A blank prompt is simply omitted: the field is optional.
  if (prompt !== 'unused' && form.prompt.trim() !== '') body.prompt = form.prompt;
  body.strict = form.strict;
  const takes = (name: string) => declared === undefined || name in declared;
  if (form.negativePrompt && takes('negative_prompt')) body.negative_prompt = form.negativePrompt;
  if (form.seed && takes('seed')) body.seed = Number(form.seed);
  if (mediaType === 'image' && form.size) body.size = form.size;
  return body;
}

/** A body kept in history, as it can be sent now: one result a request
 *  (`n`), and a `size` for an image only. */
export function resendable(kind: RunKind, body: Record<string, unknown>): Record<string, unknown> {
  const rest = { ...body };
  delete rest.n;
  if (kind !== 'image') delete rest.size;
  return rest;
}

/**
 * The size actually sent: the user's pick while the model offers it, else the
 * model's first size, else whatever was typed for a free-form size. Derived
 * rather than stored, so a model switch can never carry a size the new model
 * does not offer — and there is no schema effect racing a stale response.
 */
export function effectiveSize(chosen: string, options: string[]): string {
  if (options.length === 0) return chosen;
  return options.includes(chosen) ? chosen : options[0];
}
