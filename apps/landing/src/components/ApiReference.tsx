'use client';

/**
 * In-page REST API reference, rendered natively in the site's dark theme.
 *
 * Replaces the previously-embedded Redoc widget (which shipped its own white,
 * three-pane app and clashed hard with the page). We read the OpenAPI spec at
 * build time and render it with the same visual language as {@link
 * ModelsReference}: tag groups, collapsible endpoint rows, each with an address
 * of its own (`…#create_api_key`), and expandable detail: what the operation
 * does, a copyable curl call, parameters and request/response schemas.
 */
import { useMemo, useState } from 'react';
import { useTranslations } from 'next-intl';
import { Check, Copy, Download, UserRound } from 'lucide-react';
import spec from '../../public/openapi.json';
import { buildApiModel, type Endpoint, type Field, type OpenApiSpec } from '@/lib/openapi';
import { REQUEST_EXAMPLES } from '@/lib/request-examples';
import { endpointText, finder } from '@/lib/search';
import { ApiLine, ApiText } from './ApiText';
import { RowLink } from './RowLink';
import { useCopy } from './useCopy';
import { useOpenRows } from './useOpenRows';
import styles from './ApiReference.module.css';

const MODEL = buildApiModel(spec as unknown as OpenApiSpec, REQUEST_EXAMPLES);
const IDS: ReadonlySet<string> = new Set(MODEL.groups.flatMap((g) => g.endpoints.map((e) => e.id)));
/** What each operation can be found by, as `finder` compares it. */
const TEXTS = new Map(MODEL.groups.flatMap((g) => g.endpoints.map((e) => [e.id, endpointText(e, g)])));
type Translate = ReturnType<typeof useTranslations>;

const METHOD_CLASS: Record<string, string> = {
  get: styles.get,
  post: styles.post,
  put: styles.put,
  patch: styles.patch,
  delete: styles.delete,
  head: styles.head,
  options: styles.options,
};

/** A command or an answer, with a button that copies it. */
function Code({ text, label }: { text: string; label: string }) {
  const [copied, copy] = useCopy();
  return (
    <div className={styles.code}>
      <button type="button" className={styles.copy} aria-label={label} onClick={() => copy(text)}>
        {copied ? <Check size={14} /> : <Copy size={14} />}
      </button>
      <pre tabIndex={0}>
        <code>{text}</code>
      </pre>
    </div>
  );
}

/** Whether a field or parameter has to be sent. */
function Need({ required, t }: { required: boolean; t: Translate }) {
  return <span className={required ? styles.req : styles.opt}>{t(required ? 'required' : 'optional')}</span>;
}

/** Recursive schema field list — name · type · constraints · description. */
function FieldList({ fields, t, depth = 0 }: { fields: Field[]; t: Translate; depth?: number }) {
  return (
    <ul className={styles.fields} style={depth ? { marginLeft: 14 } : undefined}>
      {fields.map((f) => (
        <li key={f.name} className={styles.field}>
          <div className={styles.fieldHead}>
            <code className={styles.fieldName}>{f.name}</code>
            <span className={styles.fieldType}>{f.type}</span>
            <Need required={f.required} t={t} />
            {f.default !== undefined && <span className={styles.fieldMeta}>{t('defaultEq', { v: f.default })}</span>}
            {f.constraint && <span className={styles.fieldMeta}>{f.constraint}</span>}
          </div>
          {f.description && <ApiText className={styles.fieldDesc} text={f.description} />}
          {f.enumValues && (
            <div className={styles.enums}>
              {f.enumValues.map((v) => (
                <code key={v} className={styles.enum}>
                  {v}
                </code>
              ))}
            </div>
          )}
          {f.fields && <FieldList fields={f.fields} t={t} depth={depth + 1} />}
        </li>
      ))}
    </ul>
  );
}

function statusClass(status: string): string {
  if (status.startsWith('2')) return styles.ok;
  if (status.startsWith('3')) return styles.redirect;
  if (status.startsWith('4')) return styles.warn;
  return styles.err;
}

function EndpointRow({ ep, t, open, onToggle }: { ep: Endpoint; t: Translate; open: boolean; onToggle: () => void }) {
  return (
    <li id={ep.id} className={styles.row}>
      <button
        type="button"
        className={styles.rowHead}
        aria-expanded={open}
        onClick={onToggle}
      >
        <span className={styles.chevron} aria-hidden="true" />
        <span className={`${styles.method} ${METHOD_CLASS[ep.method]}`}>{ep.method}</span>
        <code className={styles.path}>{ep.path}</code>
        <span className={styles.summary}>
          <ApiLine text={ep.title} />
        </span>
        {ep.auth === 'session' && (
          <span className={styles.person}>
            <UserRound size={12} aria-hidden="true" /> {t('authSessionShort')}
          </span>
        )}
        {ep.deprecated && <span className={styles.deprecated}>{t('deprecated')}</span>}
      </button>

      {open && (
        <div className={styles.detail}>
          <div className={styles.detailHead}>
            <p className={styles.auth}>
              <ApiLine text={t(ep.auth === 'session' ? 'authSession' : ep.auth === 'none' ? 'authNone' : 'authKey')} />
            </p>
            <RowLink id={ep.id} />
          </div>
          {ep.text && <ApiText className={styles.endpointDesc} text={ep.text} />}

          <section className={styles.block}>
            <h4 className={styles.blockTitle}>{t('example')}</h4>
            <Code text={ep.curl} label={t('copy')} />
          </section>

          {ep.params.length > 0 && (
            <section className={styles.block}>
              <h4 className={styles.blockTitle}>{t('parameters')}</h4>
              <ul className={styles.fields}>
                {ep.params.map((p) => (
                  <li key={`${p.in}-${p.name}`} className={styles.field}>
                    <div className={styles.fieldHead}>
                      <code className={styles.fieldName}>{p.name}</code>
                      <span className={styles.fieldType}>{p.type}</span>
                      <span className={styles.in}>{p.in}</span>
                      <Need required={p.required} t={t} />
                      {p.constraint && <span className={styles.fieldMeta}>{p.constraint}</span>}
                    </div>
                    {p.description && <ApiText className={styles.fieldDesc} text={p.description} />}
                  </li>
                ))}
              </ul>
            </section>
          )}

          {ep.bodyFields && (
            <section className={styles.block}>
              <h4 className={styles.blockTitle}>
                {t('requestBody')}
                {ep.bodySchemaName && <code className={styles.schemaName}>{ep.bodySchemaName}</code>}
                {!ep.bodyRequired && <span className={styles.opt}>{t('optionalBody')}</span>}
              </h4>
              <FieldList fields={ep.bodyFields} t={t} />
            </section>
          )}

          {ep.responses.length > 0 && (
            <section className={styles.block}>
              <h4 className={styles.blockTitle}>{t('responses')}</h4>
              <div className={styles.responses}>
                {ep.responses.map((r) => (
                  <div key={r.status} className={styles.response}>
                    <div className={styles.responseHead}>
                      <span className={`${styles.status} ${statusClass(r.status)}`}>{r.status}</span>
                      <span className={styles.responseDesc}>{r.description && <ApiLine text={r.description} />}</span>
                      {r.schemaName && <code className={styles.schemaName}>{r.schemaName}</code>}
                    </div>
                    {r.example && <Code text={r.example} label={t('copy')} />}
                  </div>
                ))}
              </div>
            </section>
          )}
        </div>
      )}
    </li>
  );
}

export function ApiReference() {
  const t = useTranslations('reference');
  const [query, setQuery] = useState('');
  const { open, toggle } = useOpenRows(IDS, () => setQuery(''));
  const base = process.env.NEXT_PUBLIC_BASE_PATH ?? '';

  const groups = useMemo(() => {
    const has = finder(query);
    return MODEL.groups.map((g) => ({ ...g, endpoints: g.endpoints.filter((e) => has(TEXTS.get(e.id) ?? '')) })).filter((g) => g.endpoints.length > 0);
  }, [query]);

  return (
    <div className={`container ${styles.wrap}`}>
      <div className={styles.meta}>
        <div className={styles.metaText}>
          <span className={styles.version}>v{MODEL.version}</span>
          {MODEL.license && <span className={styles.license}>{MODEL.license}</span>}
          <span className={styles.endpointCount}>{t('endpointCount', { n: MODEL.count })}</span>
        </div>
        <a className={`btn btn-secondary ${styles.download}`} href={`${base}/openapi.json`} download>
          <Download size={15} />
          {t('downloadSpec')}
        </a>
      </div>

      <input
        type="search"
        className={styles.search}
        placeholder={t('searchEndpoints')}
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        aria-label={t('searchEndpoints')}
      />

      {groups.length === 0 ? (
        <p className={styles.empty}>{t('noEndpoints')}</p>
      ) : (
        groups.map((g) => (
          <div key={g.name} className={styles.group}>
            <h3 className={styles.tag}>
              {g.name}
              <span className={styles.count}>{g.endpoints.length}</span>
              {g.description && <span className={styles.tagDesc}>{g.description}</span>}
            </h3>
            <ul className={styles.rows}>
              {g.endpoints.map((ep) => (
                <EndpointRow key={ep.id} ep={ep} t={t} open={open.has(ep.id)} onToggle={() => toggle(ep.id)} />
              ))}
            </ul>
          </div>
        ))
      )}
    </div>
  );
}
