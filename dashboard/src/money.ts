// Money, as every page shows it. A price and a single charge are never rounded,
// since a generation can cost a small part of a cent; a sum of many is, to the
// cent. Kept free of React so it is unit-tested.

/** How many decimals a number really has. A double carries some fifteen digits
 *  in all, and a sum of many charges fewer: twelve are looked at, wherever the
 *  point stands, so binary noise (0.1 * 3, 3878.4250000000006) is no digit. */
function decimalsOf(x: number): number {
  const beforePoint = x === 0 ? 0 : Math.floor(Math.log10(Math.abs(x)));
  const fraction = Math.abs(x).toFixed(Math.min(12, Math.max(2, 11 - beforePoint))).split('.')[1];
  return fraction.replace(/0+$/, '').length;
}

/**
 * A dollar amount as the API serves it, a quote or a charge: every digit it
 * has and at least two (`$0.00033`, `$0.2113536`, `$3.20`).
 */
export function formatCost(usd: number): string {
  return `$${usd.toFixed(Math.max(2, decimalsOf(usd)))}`;
}

const TO_THE_CENT = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' });

/** A sum of charges, a budget: to the cent, its thousands apart (`$3,878.43`). Below a dollar, where a cent is much of it, all of it. */
export function formatTotal(usd: number): string {
  return Math.abs(usd) < 1 ? formatCost(usd) : TO_THE_CENT.format(usd);
}

/** What is charged for `usd` of a provider's work: with what the gateway adds to it, in percent, where it adds anything. */
export function charged(usd: number, markupPercent: number | null | undefined): number {
  return usd * (1 + (markupPercent ?? 0) / 100);
}

/** A price with what it buys: `$0.2113536 / request`, the one a model's plainest request has. */
export function formatPrice(usd: number): string {
  return `${formatCost(usd)} / request`;
}
