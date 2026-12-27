import { useState } from 'react';
import type { ChangeEvent } from 'react';
import { X } from 'lucide-react';
import { errorText } from '../errors';
import { newId } from '../ids';
import type { MergedRole, RefEntry } from './types';
import { appliesTo, roleLabel } from './params';
import { formatMiB, inlineBudget, isFetchableUrl, readAsDataUrl, refsOfRoles } from './ref-images';
import { useUploads } from './useUploads';

interface Props {
  roles: MergedRole[];
  refs: RefEntry[];
  /** The tightest `max_total` among the selected models. */
  maxTotal?: number;
  /** The largest request the model takes, in bytes: an image that goes `inline` must fit inside it. */
  maxRequestBytes?: number;
  totalSelected: number;
  /** Takes a change to the list, not a list: a file can arrive after others were added. */
  onChange: (change: (refs: RefEntry[]) => RefEntry[]) => void;
  disabled?: boolean;
}

/**
 * Reference images, one block per role the selected models accept — `init`
 * for image-to-3D / image-to-image, `view-*` for multiview. Each image is a URL
 * the server fetches, or a file of this computer, sent to litegen once when it
 * is picked; the server hands it to the provider in whichever form that
 * provider takes, so the picker never has to know. Each model is sent only the
 * roles it declares (see `refsForModel`), so a role's applicability note says
 * who it reaches.
 */
export default function RefImagesField({ roles, refs, maxTotal, maxRequestBytes, totalSelected, onChange, disabled }: Props) {
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const uploads = useUploads();
  if (roles.length === 0) return null;

  // Only the references in a role these models take count toward the caps.
  const shown = refsOfRoles(refs, roles);
  const atTotalCap = maxTotal != null && shown.length >= maxTotal;
  const setError = (role: string, msg: string) => setErrors(prev => ({ ...prev, [role]: msg }));

  const add = (entry: Omit<RefEntry, 'id'>): string => {
    const id = newId();
    onChange(now => [...now, { ...entry, id }]);
    setError(entry.role, '');
    return id;
  };
  const change = (id: string, patch: Partial<RefEntry>) => onChange(now => now.map(x => (x.id === id ? { ...x, ...patch } : x)));
  const remove = ({ id, preview }: Pick<RefEntry, 'id' | 'preview'>) => {
    uploads.stop(id);
    if (preview) URL.revokeObjectURL(preview);
    onChange(now => now.filter(x => x.id !== id));
  };

  const addUrl = (role: string) => {
    const url = (drafts[role] ?? '').trim();
    if (!isFetchableUrl(url)) {
      setError(role, 'Enter an http(s) URL the server can fetch.');
      return;
    }
    add({ role, type: 'url', value: url });
    setDrafts(prev => ({ ...prev, [role]: '' }));
  };

  const addFile = async ({ role, inline }: MergedRole, e: ChangeEvent<HTMLInputElement>) => {
    const input = e.target;
    const file = input.files?.[0];
    input.value = ''; // let the same file be picked again after a removal
    if (!file) return;
    if (file.type && !file.type.startsWith('image/')) return setError(role, `${file.name} is not an image.`);
    if (inline) {
      const budget = maxRequestBytes === undefined ? Infinity : inlineBudget(maxRequestBytes);
      if (file.size > budget) {
        return setError(role, `${file.name} is ${formatMiB(file.size)}. It goes inside the request, so it may be ${formatMiB(budget)} at most.`);
      }
      try {
        add({ role, type: 'base64', value: await readAsDataUrl(file), name: file.name });
      } catch {
        setError(role, `${file.name} could not be read.`);
      }
      return;
    }
    const preview = URL.createObjectURL(file);
    const id = add({ role, type: 'upload', value: '', name: file.name, preview });
    try {
      const upload = await uploads.send(id, file);
      if (upload && upload.kind !== 'image') throw new Error(`${file.name} is not an image.`);
      if (upload) change(id, { value: upload.id });
    } catch (why) {
      remove({ id, preview });
      setError(role, errorText(why));
    }
  };

  return (
    <div className="pg-refs" data-testid="pg-refs">
      <div className="pg-refs-title">
        Reference images
        {maxTotal != null && <span className="pg-param-applies" data-testid="pg-refs-total">{shown.length}/{maxTotal}</span>}
      </div>
      {roles.map(r => {
        const tid = `pg-ref-${r.role}`;
        const mine = refs.filter(x => x.role === r.role);
        const canAdd = !disabled && !atTotalCap && mine.length < r.maxCount;
        const applies = appliesTo(r.models, totalSelected);
        const requiredFor = r.requiredBy.length === totalSelected
          ? 'required'
          : r.requiredBy.length ? `required by ${r.requiredBy.map(m => m.split('/').pop()).join(', ')}` : '';
        return (
          <div key={r.role} className="pg-ref-role" data-testid={tid}>
            <div className="pg-param-head">
              <span className="pg-param-label">
                {roleLabel(r.role)} <code className="pg-ref-key">{r.role}</code>
                {requiredFor && <span className="pg-ref-required" data-testid={`${tid}-required`}>{requiredFor}</span>}
              </span>
              {applies && <span className="pg-param-applies" data-testid={`${tid}-applies`}>{applies}</span>}
            </div>
            {mine.length > 0 && (
              <ul className="pg-ref-list">
                {mine.map((x, i) => (
                  <li key={x.id} className="pg-ref-item" data-testid={`${tid}-item-${i}`}>
                    {/* Of an upload from an earlier visit, or a generation, there is only the id. */}
                    {(x.type === 'upload' || x.type === 'generation') && !x.preview
                      ? <span className="pg-ref-thumb" />
                      : <img src={x.preview ?? x.value} alt="" className="pg-ref-thumb" loading="lazy" />}
                    <span className="pg-ref-name" title={x.type === 'url' ? x.value : x.name}>
                      {x.type === 'url' ? x.value : x.name ?? (x.type === 'generation' ? `the image of ${x.value}` : 'an uploaded image')}
                      {x.type === 'upload' && !x.value && ' · sending…'}
                    </span>
                    {/* A keyframe is pinned at a time (3D doc §5); blank lets
                        the model spread its keyframes itself. */}
                    {r.role === 'keyframe' && (
                      <label className="pg-ref-time">
                        at
                        <input type="number" className="input" min={0} step="any" placeholder="auto"
                          data-testid={`${tid}-time-${i}`} aria-label={`Keyframe ${i + 1} time in seconds`}
                          value={x.time_s ?? ''} disabled={disabled}
                          onChange={e => change(x.id, { time_s: e.target.value })} />
                        s
                      </label>
                    )}
                    <button type="button" className="pg-ref-remove" aria-label={`Remove ${roleLabel(r.role).toLowerCase()} ${i + 1}`}
                      data-testid={`${tid}-remove-${i}`} disabled={disabled}
                      onClick={() => remove(x)}>
                      <X size={12} aria-hidden="true" />
                    </button>
                  </li>
                ))}
              </ul>
            )}
            {canAdd && (
              <div className="pg-ref-add">
                {!r.inline && (
                  <>
                    <input type="url" className="input" placeholder="https://… image URL" data-testid={`${tid}-url`}
                      aria-label={`${roleLabel(r.role)} URL`}
                      value={drafts[r.role] ?? ''}
                      onChange={e => setDrafts(prev => ({ ...prev, [r.role]: e.target.value }))}
                      onKeyDown={e => { if (e.key === 'Enter') { e.preventDefault(); addUrl(r.role); } }} />
                    <button type="button" className="btn btn-secondary" data-testid={`${tid}-add-url`}
                      disabled={!(drafts[r.role] ?? '').trim()} onClick={() => addUrl(r.role)}>Add</button>
                  </>
                )}
                <label className="btn btn-secondary pg-ref-upload">
                  Upload
                  <input type="file" accept="image/*" data-testid={`${tid}-file`} className="pg-ref-file"
                    aria-label={`${roleLabel(r.role)} file`} onChange={e => void addFile(r, e)} />
                </label>
              </div>
            )}
            {/* Only where the count says something: a single optional slot
                (each multiview view) needs no "0/1" under it. */}
            {(r.maxCount > 1 || r.minCount > 0) && (
              <span className="pg-param-description" data-testid={`${tid}-count`}>
                {mine.length}/{r.maxCount}
                {r.minCount > 0 && ` · at least ${r.minCount}`}
              </span>
            )}
            {errors[r.role] && <span className="pg-ref-error" role="alert" data-testid={`${tid}-error`}>{errors[r.role]}</span>}
          </div>
        );
      })}
    </div>
  );
}
