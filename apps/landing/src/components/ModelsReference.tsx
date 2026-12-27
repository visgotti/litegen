'use client';

/**
 * Browsable per-model capability reference. Renders the build-generated
 * `MODELS` catalog (from models/*.yaml) grouped by provider, with a search by
 * words, a filter by what a model makes, and expandable rows, each with an
 * address of its own (`…#fal/flux-schnell`). A row's head says what the model
 * does and its exact price per unit; its details give the full spec — the vendor's lifecycle,
 * sizes (listed, or freeform bounds), aspect ratios (and the frame images
 * that set the shape instead), reference-image roles (those never sent
 * together, and a last frame that needs a first), prompt limits, parameters
 * with their limits, and the price with its rules.
 * The wording lives in src/lib/{price,model}-format.mjs, tested in scripts/.
 */
import { useMemo, useState } from 'react';
import { useLocale, useTranslations } from 'next-intl';
import { MODELS, type ModelEntry } from '@/config/models.generated';
import providerBrands from '@/config/providers.json';
import { finder, modelText } from '@/lib/search';
import { formatUsd, priceDefaultText, priceText, ruleText } from '@/lib/price-format.mjs';
import { aspectRatioFramesText, lifecycleText, needsFirstFrameText, notWithText, paramLimitsText, presetText, sizeRangeText } from '@/lib/model-format.mjs';
import { ApiText } from './ApiText';
import { RowLink } from './RowLink';
import { useOpenRows } from './useOpenRows';
import styles from './ModelsReference.module.css';

const BRANDS = new Map(providerBrands.map((p) => [p.id, p.name]));
const brandOf = (provider: string) => BRANDS.get(provider) ?? provider;
const IDS: ReadonlySet<string> = new Set(MODELS.map((m) => m.id));

/** What a model makes, as the filter has it. */
const KINDS = ['image', 'video', 'model3d'] as const;
type Kind = 'all' | (typeof KINDS)[number];

/** The prompt line of a model that takes none, by what it works on instead. */
const NO_PROMPT: Record<NonNullable<ModelEntry['worksOn']> | 'image', string> = {
  image: 'noPrompt',
  sourceModel: 'noPromptSourceModel',
  sourceVideo: 'noPromptSourceVideo',
  segmentation: 'noPromptSegmentation',
};

export function ModelsReference() {
  const t = useTranslations('reference');
  const locale = useLocale();
  const [query, setQuery] = useState('');
  const [kind, setKind] = useState<Kind>('all');
  const { open, toggle } = useOpenRows(IDS, () => {
    setQuery('');
    setKind('all');
  });

  const texts = useMemo(() => MODELS.map((m) => modelText(m, brandOf(m.provider), t)), [t]);
  const found = useMemo(() => {
    const has = finder(query);
    return MODELS.filter((_, i) => has(texts[i]));
  }, [query, texts]);
  const counts: Record<Kind, number> = { all: found.length, image: 0, video: 0, model3d: 0 };
  for (const m of found) counts[m.output] += 1;

  const groups = useMemo(() => {
    const byProvider = new Map<string, ModelEntry[]>();
    for (const m of found) {
      if (kind !== 'all' && m.output !== kind) continue;
      byProvider.set(m.provider, [...(byProvider.get(m.provider) ?? []), m]);
    }
    return [...byProvider].map(([provider, models]) => ({ provider, brand: brandOf(provider), models })).sort((a, b) => a.brand.localeCompare(b.brand));
  }, [found, kind]);

  return (
    <section id="models" className={styles.section}>
      <div className="container">
        <header className={styles.head}>
          <h2 className={styles.heading}>{t('modelsHeading')}</h2>
          <p className={styles.sub}>{t('modelsSub')}</p>
        </header>

        <div className={styles.tools}>
          <input
            type="search"
            className={styles.search}
            placeholder={t('searchPlaceholder')}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            aria-label={t('searchPlaceholder')}
          />
          <div className={styles.kinds} role="group" aria-label={t('kindsLabel')}>
            {(['all', ...KINDS] as const).map((k) => (
              <button key={k} type="button" className={styles.kindChip} aria-pressed={kind === k} onClick={() => setKind(k)}>
                {t(`kinds.${k}`)} <span className={styles.kindCount}>{counts[k]}</span>
              </button>
            ))}
          </div>
        </div>
        <div className={styles.note}>
          <p>{t('priceNote')}</p>
          <details>
            <summary>{t('priceNoteMore')}</summary>
            <p>{t('priceNoteRules')}</p>
          </details>
        </div>

        {groups.length === 0 ? (
          <p className={styles.empty}>{t('noResults')}</p>
        ) : (
          groups.map(({ provider, brand, models }) => (
            <div key={provider} className={styles.group}>
              <h3 className={styles.provider}>
                {brand}
                <span className={styles.count}>{models.length}</span>
              </h3>
              <ul className={styles.rows}>
                {models.map((m) => {
                  const isOpen = open.has(m.id);
                  return (
                    <li key={m.id} id={m.id} className={styles.row}>
                      <button
                        type="button"
                        className={styles.rowHead}
                        aria-expanded={isOpen}
                        onClick={() => toggle(m.id)}
                      >
                        <span className={styles.chevron} aria-hidden="true" />
                        <code className={styles.id}>{m.id}</code>
                        <span className={styles.badges}>
                          {m.modalities.map((mod) => (
                            <span key={mod} className={styles.badge}>
                              {t(`modality.${mod}`)}
                            </span>
                          ))}
                          <span className={`${styles.badge} ${styles[m.output]}`}>{t(`kinds.${m.output}`)}</span>
                          {m.task !== 'generate' && (
                            <span className={`${styles.badge} ${styles.task}`} data-task={m.task}>
                              {m.task}
                            </span>
                          )}
                          {/* Deprecated from deprecated_at on, or once a shutdown date is
                              announced (schema.rs status_on); the dates are in the details. */}
                          {(m.lifecycle?.deprecatedAt || m.lifecycle?.retiresAt) && (
                            <span className={`${styles.badge} ${styles.deprecated}`}>{t('deprecated')}</span>
                          )}
                        </span>
                        <span className={styles.metaRow}>
                          {m.maxRefImages > 0 && (
                            <span className={styles.refs}>
                              {t('refsShort', { n: m.maxRefImages })}
                            </span>
                          )}
                          {m.pricing && (
                            <span className={styles.price}>
                              {priceText(m, t, locale)}
                              {m.pricing.rules.length > 0 && (
                                <span className={styles.varies}> · {t('priceVaries')}</span>
                              )}
                            </span>
                          )}
                        </span>
                      </button>

                      {isOpen && (
                        <div className={styles.detail}>
                          <div className={styles.detailHead}>
                            <p className={styles.name}>{m.displayName}</p>
                            <RowLink id={m.id} />
                          </div>
                          {m.description && <ApiText className={styles.desc} text={m.description} />}
                          <dl className={styles.specs}>
                            {m.referenceUrl && (
                              <>
                                <dt>{t('docsLabel')}</dt>
                                <dd>
                                  <a
                                    className={styles.docLink}
                                    href={m.referenceUrl}
                                    target="_blank"
                                    rel="noreferrer"
                                  >
                                    {t('viewDocs')}
                                  </a>
                                </dd>
                              </>
                            )}
                            {m.lifecycle && (
                              <>
                                <dt>{t('lifecycle')}</dt>
                                <dd>{lifecycleText(m.lifecycle, t)}</dd>
                              </>
                            )}
                            {(m.sizes.length > 0 || m.sizeRange) && (
                              <>
                                <dt title={m.sizeLabel}>{t('sizes')}</dt>
                                <dd>
                                  {m.sizeRange ? sizeRangeText(m.sizeRange, t, locale) : m.sizes.join(' · ')}
                                  {m.sizeDescription && <ApiText className={styles.paramDesc} text={m.sizeDescription} />}
                                </dd>
                              </>
                            )}
                            {m.aspectRatios.length > 0 && (
                              <>
                                <dt title={m.aspectRatioLabel}>{t('aspectRatios')}</dt>
                                <dd>
                                  {m.aspectRatios.join(' · ')}
                                  {/* A frame image sets the shape instead (validator.rs check_frame_shape). */}
                                  {m.aspectRatioFrames && (
                                    <p className={styles.paramDesc}>{aspectRatioFramesText(m.aspectRatioFrames, t, locale)}</p>
                                  )}
                                  {m.aspectRatioDescription && <ApiText className={styles.paramDesc} text={m.aspectRatioDescription} />}
                                </dd>
                              </>
                            )}
                            <dt>{t('referenceImages')}</dt>
                            <dd>
                              {m.maxRefImages === 0
                                ? t('none')
                                : t('refsRoles', {
                                    n: m.maxRefImages,
                                    roles: m.refRoles.map((r) => r.name).join(', ') || '—',
                                  })}
                              {/* Roles never sent together (validator.rs check_refs: ref_role_conflict). */}
                              {notWithText(m.refRoles, t, locale).map((line) => (
                                <p key={line} className={styles.paramDesc}>{line}</p>
                              ))}
                              {/* An image sent without the first frame its role needs: a last frame, or a reference on
                                  Runway's Kling O3 (validator.rs check_video_request: ref_role_required). */}
                              {needsFirstFrameText(m.refRoles, t, locale).map((line) => (
                                <p key={line} className={styles.paramDesc}>{line}</p>
                              ))}
                            </dd>
                            <dt>{t('prompt')}</dt>
                            <dd>
                              {/* max_length 0 is the catalog's "takes no prompt at all",
                                  not a zero-character limit: the model works from its input
                                  image, its source mesh or clip, or the prompts it segments by. */}
                              {m.promptLimits.maxLength === 0 ? (
                                t(NO_PROMPT[m.worksOn ?? 'image'])
                              ) : (
                                <>
                                  {m.promptLimits.required ? t('required') : t('optional')}
                                  {m.promptLimits.maxLength
                                    ? ` · ${t('maxChars', { n: m.promptLimits.maxLength })}`
                                    : ''}
                                </>
                              )}
                            </dd>
                            {m.params.length > 0 && (
                              <>
                                <dt>{t('params')}</dt>
                                <dd>
                                  <ul className={styles.params}>
                                    {m.params.map((p) => {
                                      const limits = paramLimitsText(p, t, locale);
                                      return (
                                        <li key={p.name}>
                                          <code title={p.label}>{p.name}</code>{' '}
                                          <span className={styles.kind}>{p.kind}</span>
                                          {p.enum && <> {p.enum.join(' | ')}</>}
                                          {/* A number that takes a list takes only those values:
                                              the validator refuses anything between them. */}
                                          {p.values && <> {p.values.join(' | ')}</>}
                                          {p.name === 'output_formats' && (
                                            <span className={styles.default}> · {t('formatsNote')}</span>
                                          )}
                                          {!p.values && (p.min !== undefined || p.max !== undefined) && (
                                            <>
                                              {' '}
                                              [{p.min ?? '−∞'}, {p.max ?? '∞'}]
                                            </>
                                          )}
                                          {p.default !== undefined && (
                                            <span className={styles.default}>
                                              {' '}
                                              {t('defaultEq', {
                                                v: Array.isArray(p.default) ? p.default.join(', ') : String(p.default),
                                              })}
                                            </span>
                                          )}
                                          {limits.length > 0 && (
                                            <span className={styles.default}> · {limits.join(' · ')}</span>
                                          )}
                                          {p.description && <ApiText className={styles.paramDesc} text={p.description} />}
                                          {p.presets && p.presets.length > 0 && (
                                            <>
                                              <p className={styles.paramDesc}>{t('presets', { n: p.presets.length })}</p>
                                              <ul className={styles.presets} tabIndex={0} aria-label={p.name}>
                                                {p.presets.map((preset) => (
                                                  <li key={preset.id}>{presetText(preset)}</li>
                                                ))}
                                              </ul>
                                            </>
                                          )}
                                        </li>
                                      );
                                    })}
                                  </ul>
                                </dd>
                              </>
                            )}
                            {m.pricing && (
                              <>
                                <dt>{t('price')}</dt>
                                <dd>
                                  <p className={styles.priceLine}>{priceDefaultText(m, t, locale)}</p>
                                  {m.pricing.rules.length > 0 && (
                                    <>
                                      <p className={styles.priceLine}>
                                        {t('priceRulesIntro', { zero: formatUsd(0, locale) })}
                                      </p>
                                      <ol className={styles.priceRules} tabIndex={0} aria-label={t('priceRules')}>
                                        {m.pricing.rules.map((rule, i) => (
                                          <li key={i}>{ruleText(rule, t, locale)}</li>
                                        ))}
                                      </ol>
                                    </>
                                  )}
                                </dd>
                              </>
                            )}
                            {m.tags.length > 0 && (
                              <>
                                <dt>{t('tags')}</dt>
                                <dd className={styles.tags}>
                                  {m.tags.map((tag) => (
                                    <span key={tag} className={styles.tag}>
                                      {tag}
                                    </span>
                                  ))}
                                </dd>
                              </>
                            )}
                          </dl>
                        </div>
                      )}
                    </li>
                  );
                })}
              </ul>
            </div>
          ))
        )}
      </div>
    </section>
  );
}
