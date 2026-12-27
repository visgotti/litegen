// Which cases of a matrix a run judges: `--fixtures` and `--formats`.
import { DAE_KEEP } from './dae-keep.mjs';
import { usdVariantCase } from './usd-variants.mjs';

/**
 * A manifest's case as the judges read it, with what it was written with named
 * in `variant`: `dae-keep` is Collada (caseId), and `usdz-all`, `usdz-crate`
 * and `usdz-crate-first` (mesh_matrix --usd-variants, item 6) are USDZ.
 */
const judged = (raw) => (raw.to === DAE_KEEP ? { ...raw, to: 'dae', variant: DAE_KEEP } : (usdVariantCase(raw) ?? raw));

/**
 * The cases the filters leave, each as the manifest names it (`raw`) and as
 * the judges read it (`c`). Throws when a filter names a fixture or a format
 * the matrix lacks, or when nothing is left: a run over no case would report
 * that everything passed. (Refused imports fail a run by themselves, so a
 * matrix that holds only those goes on to list them.)
 */
export function selectCases(manifest, { fixtures, formats }) {
  const cases = manifest.cases.map((raw) => ({ raw, c: judged(raw) }));
  const converts = ({ from }) => from !== 'scene' && from !== 'single';
  const has = {
    fixture: Object.keys(manifest.fixtures),
    format: [...new Set(cases.flatMap(({ c }) => (converts(c) ? [c.from, c.to] : [c.to])))].sort(),
  };
  for (const [kind, wanted] of [['fixture', fixtures], ['format', formats]]) {
    const unknown = (wanted ?? []).filter((name) => !has[kind].includes(name));
    if (unknown.length) throw new Error(`no ${kind} ${unknown.join(', ')} in the matrix; it has ${has[kind].join(', ')}`);
  }
  const left = cases.filter(({ c }) => (!fixtures || fixtures.includes(c.fixture)) && (!formats || (formats.includes(c.to) && (!converts(c) || formats.includes(c.from)))));
  if (!left.length && !manifest.import_errors?.length) {
    throw new Error(cases.length ? 'no case is left: every one is outside --fixtures or --formats' : 'the matrix has no case to verify');
  }
  return left;
}
