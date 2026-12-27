import { useMemo, useState } from 'react';
import type { Dispatch, SetStateAction } from 'react';
import type { ImageGenerationRequest } from '@litegen/sdk';
import type { MergedExtra, MergedParam, MergedRole, SharedFormState } from './types';
import {
  buildRequestForModel,
  defaultForSpec,
  maxTotalRefs,
  mergeExtras,
  mergeParams,
  mergeRefRoles,
  stillOffered,
} from './params';
import { useModelSchemas, type ModelSchemas } from './useModelSchemas';

interface UnifiedParams extends ModelSchemas {
  merged: MergedParam[];
  /** Reference-image roles the selected models accept. */
  roles: MergedRole[];
  /** The tightest `max_total` among the selected models, if any declares one. */
  maxRefs: number | undefined;
  /** Provider-passthrough keys the selected models allow. */
  extras: MergedExtra[];
  form: Form;
  /** What each control shows: the user's value, else the schema's default. */
  params: Record<string, unknown>;
  setForm: Dispatch<SetStateAction<Form>>;
  setParam: (name: string, value: unknown) => void;
  /** Forget the user's value so the model's own default applies again. */
  resetParam: (name: string) => void;
  buildRequests: (modelIds: string[], prompt: string) => Array<{ modelId: string; request: ImageGenerationRequest }>;
}

/** The prompt is the page's: Single and Compare share it. */
type Form = Omit<SharedFormState, 'prompt'>;
const INITIAL: Form = { n: '1', strict: true, seed: '', params: {}, refs: [], extra: {} };

/** `skip` names params the caller renders a dedicated control for; `from` is what the form begins with. */
export function useUnifiedParams(selectedIds: string[], skip?: ReadonlySet<string>, from?: Partial<Form>): UnifiedParams {
  const read = useModelSchemas(selectedIds);
  const { schemasById } = read;
  const merged = useMemo(() => mergeParams(schemasById, skip), [schemasById, skip]);
  const roles = useMemo(() => mergeRefRoles(schemasById), [schemasById]);
  const maxRefs = useMemo(() => maxTotalRefs(schemasById), [schemasById]);
  const extras = useMemo(() => mergeExtras(schemasById), [schemasById]);
  const [form, setForm] = useState({ ...INITIAL, ...from });

  // Derive display values during render: a stored override wins, else the
  // spec default. No effect/state-sync needed — params no longer present in
  // `merged` simply fall out, and untouched params show their default. Only
  // `set` is ever sent: what the user set, of what every model still offers.
  const set = useMemo(() => (selectedIds.length > 1 ? stillOffered(merged, form.params) : form.params), [selectedIds.length, merged, form.params]);
  const params = useMemo(() => {
    const out: Record<string, unknown> = {};
    for (const p of merged) {
      // Their own defaults differ: a box would say on or off for all of them.
      const unset = p.mixed && p.spec.kind === 'bool' ? '' : defaultForSpec(p.spec);
      out[p.name] = p.name in set ? set[p.name] : unset;
    }
    return out;
  }, [merged, set]);

  const setParam = (name: string, value: unknown) =>
    setForm(prev => ({ ...prev, params: { ...prev.params, [name]: value } }));

  const resetParam = (name: string) =>
    setForm(prev => {
      const rest = { ...prev.params };
      delete rest[name];
      return { ...prev, params: rest };
    });

  const buildRequests: UnifiedParams['buildRequests'] = (modelIds, prompt) =>
    modelIds
      .filter(id => schemasById[id])
      .map(id => ({
        modelId: id,
        request: buildRequestForModel(id, schemasById[id], { ...form, params: set, prompt }),
      }));

  return { merged, roles, maxRefs, extras, form, params, setForm, setParam, resetParam, buildRequests, ...read };
}
