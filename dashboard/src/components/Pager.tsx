/** Previous, Next, and where the list stands. Nothing for a list of one page. */
export default function Pager({ page, pages, total, onPage, testid }: {
  page: number;
  pages: number;
  /** "12 entries", when the list says how many there are. */
  total?: string;
  onPage: (page: number) => void;
  testid: string;
}) {
  if (pages <= 1 && page <= 1) return null;
  return (
    <div className="pagination">
      <button type="button" className="btn btn-secondary" data-testid={`${testid}-prev`} disabled={page <= 1} onClick={() => onPage(page - 1)}>Previous</button>
      <span className="pagination-info" data-testid={`${testid}-info`}>Page {page} of {Math.max(pages, 1)}{total ? ` (${total})` : ''}</span>
      <button type="button" className="btn btn-secondary" data-testid={`${testid}-next`} disabled={page >= pages} onClick={() => onPage(page + 1)}>Next</button>
    </div>
  );
}
