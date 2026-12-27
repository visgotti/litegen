import { formatCost, formatTotal } from '../money';

/** A sum of money, to the cent. Where that is not all of it, all of it is in its title. */
export default function Total({ usd }: { usd: number }) {
  const [sum, exact] = [formatTotal(usd), formatCost(usd)];
  return <span title={sum.replaceAll(',', '') === exact ? undefined : exact}>{sum}</span>;
}
