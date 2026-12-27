/** What a list, or a page of this dashboard, is asked for, by the API's own names. What is blank asks for nothing. */
export type Asked = Readonly<Record<string, string | number | undefined>>;

export function queryOf(asked: Asked): string {
  return new URLSearchParams(Object.entries(asked).filter(([, v]) => v !== undefined && v !== '').map(([k, v]) => [k, String(v)])).toString();
}
