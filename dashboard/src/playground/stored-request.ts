// A logged request, back into the form the Playground sends. Kept free of
// React so that it is unit-tested.
import type { Generation, RequestArtifact, RequestLog } from '@litegen/sdk';

type Loose = Record<string, unknown>;
const looseOf = (v: unknown): Loose => (typeof v === 'object' && v !== null && !Array.isArray(v) ? (v as Loose) : {});
const listOf = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);

/** What was sent, of fields a record holds whether they were sent or not. */
const sent = (fields: Loose): Loose => Object.fromEntries(Object.entries(fields).filter(([, v]) => v != null && !(Array.isArray(v) && v.length === 0)));

/** Where a generation's record of a reference holds what the request named it by. A picture that was sent itself is recorded by its hash. */
const NAMED_BY: Record<string, string> = { url: 'url', upload: 'upload_id', generation: 'generation_id' };

/**
 * The request as it was sent, as far as litegen kept it. `lost` is how many of
 * its pictures weren't. The generation's row has the seed and the pictures, a
 * job's its params too; the log's artifact has the params of an image, and is
 * all there is of a request that failed.
 */
export function storedRequest(log: Pick<RequestLog, 'model'>, generation: Generation | null, artifact: RequestArtifact | null): { body: Loose; lost: number } {
  const { model, prompt, negative_prompt, seed, strict, extra, params, reference_images } = looseOf(looseOf(generation?.metadata).request);
  const { extra: logged, ...rest } = looseOf(artifact?.params_json);
  delete rest.response_format; // how the answer was to be sent, which the page doesn't ask

  const pictures = listOf(reference_images).map(looseOf);
  const refs = pictures.flatMap(({ type, role, ...by }) => {
    const value = by[NAMED_BY[String(type)]];
    return typeof value === 'string' ? [{ role, type, value }] : [];
  });
  const lost = generation ? pictures.length - refs.length : listOf(artifact?.refs_meta_json).length;

  return {
    body: sent({
      model: model ?? log.model,
      prompt: prompt ?? artifact?.prompt,
      negative_prompt: negative_prompt ?? artifact?.negative_prompt,
      seed,
      strict,
      ...sent(rest),
      ...sent(looseOf(params)),
      extra: extra ?? logged,
      reference_images: refs,
    }),
    lost,
  };
}
