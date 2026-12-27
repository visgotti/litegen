import { Fragment, useState, type ReactNode } from 'react';

export interface Column<T> {
  head: string;
  cell: (row: T) => ReactNode;
  className?: string;
  /** For long texts: how much of the table's width it gets, in percent, and no more. What doesn't fit is cut, line by line. */
  share?: number;
  /** Not on a small laptop, where the others need its room: it is said in what the row opens, too. */
  wideOnly?: boolean;
  /** `false`: not on a phone. The columns left are few enough for one, so a table that has such a column isn't widened there, to be pulled from side to side. */
  phone?: false;
  /** What a press on the head sorts the rows by. For a list that is all here: a page of one is in the server's order. */
  sortBy?: (row: T) => string | number;
  /** For a number that is looked for at its lowest, a price: the first press shows that. */
  least?: boolean;
}

const classes = (...names: Array<string | false | undefined>) => names.filter(Boolean).join(' ') || undefined;
/** Where a column isn't shown. */
const hidden = (c: { wideOnly?: boolean; phone?: false }) => [c.wideOnly && 'wide-only', c.phone === false && 'not-on-phone'];

const compare = (a: string | number, b: string | number) => (typeof a === 'string' && typeof b === 'string' ? a.localeCompare(b) : Number(a) - Number(b));

/**
 * Every list: its rows under their columns, and one line where there are none. A row that opens takes a press anywhere,
 * and has a button in its first column for the keyboard; what stands under an open one is its `detail`.
 */
export default function Table<T>({ testid, columns, rows, idOf, rowTestid, busy, empty, emptyTestid, opens, detail }: {
  testid?: string;
  columns: ReadonlyArray<Column<T> | false | undefined>;
  rows: readonly T[];
  idOf: (row: T) => string;
  rowTestid?: (row: T) => string;
  /** The rows answer the question before. */
  busy?: boolean;
  empty: ReactNode;
  emptyTestid?: string;
  opens?: {
    onPress: (row: T) => void;
    /** Which rows open, when not all of them do. */
    only?: (row: T) => boolean;
    /** What the button is called, for whoever can't see the row: "Open the request of 9:05". */
    label: (row: T) => string;
    testid?: (row: T) => string;
    /** For a row that opens in place: whether it is open. */
    expanded?: (row: T) => boolean;
  };
  detail?: (row: T) => ReactNode;
}) {
  const shown = columns.filter(c => !!c);
  const [sort, setSort] = useState<{ head: string; down: boolean } | null>(null);
  const by = shown.find(c => c.head === sort?.head)?.sortBy;
  const sorted = by ? [...rows].sort((a, b) => compare(by(a), by(b)) * (sort!.down ? -1 : 1)) : rows;
  // The first press shows the most, the newest, or the beginning of the alphabet.
  const press = (c: Column<T>) => setSort(now => ({ head: c.head, down: now?.head === c.head ? !now.down : !c.least && rows.length > 0 && typeof c.sortBy!(rows[0]) === 'number' }));
  return (
    <div className="table-container" aria-busy={busy}>
      <table data-testid={testid} className={shown.some(c => c.phone === false) ? 'fits-phone' : undefined}>
        <thead>
          <tr>
            {shown.map(c => (
              <th key={c.head} className={classes(...hidden(c))} style={c.share ? { width: `${c.share}%` } : undefined} aria-sort={sort?.head === c.head ? (sort.down ? 'descending' : 'ascending') : undefined}>
                {c.sortBy ? <button type="button" className="sort" onClick={() => press(c)}>{c.head}<span aria-hidden>{sort?.head !== c.head ? '↕' : sort.down ? '↓' : '↑'}</span></button> : c.head}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {sorted.map(row => ({ row, opens: opens?.only?.(row) === false ? undefined : opens })).map(({ row, opens }) => (
            <Fragment key={idOf(row)}>
              <tr data-testid={rowTestid?.(row)} className={opens && 'openable'} onClick={opens && (() => opens.onPress(row))}>
                {shown.map((c, i) => (
                  <td key={c.head} className={classes(c.share ? 'fit' : c.className, ...hidden(c))}>
                    {opens && i === 0
                      ? <button type="button" className="row-open" data-testid={opens.testid?.(row)} aria-expanded={opens.expanded?.(row)} aria-label={opens.label(row)}>{c.cell(row)}</button>
                      : c.cell(row)}
                  </td>
                ))}
              </tr>
              {detail && opens?.expanded?.(row) && <tr className="gen-detail-row"><td colSpan={shown.length}>{detail(row)}</td></tr>}
            </Fragment>
          ))}
          {rows.length === 0 && <tr><td colSpan={shown.length} className="empty-row" data-testid={emptyTestid}>{empty}</td></tr>}
        </tbody>
      </table>
    </div>
  );
}

/** Around what is pressed in a row that opens, so that the press is not the row's too. */
export function Apart({ children, className }: { children: ReactNode; className?: string }) {
  return <span className={className} onClick={e => e.stopPropagation()}>{children}</span>;
}
