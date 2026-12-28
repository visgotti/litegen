import type { TestWebhookResponse } from '@litegen/sdk';

/** What came of a try at somebody's webhook, in a few words, and whether it is good news. */
export function webhookAnswer({ delivered, status_code, error }: TestWebhookResponse): { text: string; ok: boolean } {
  const text = error ? `Not reached: ${error}` : status_code !== null ? `Answered ${status_code}` : delivered ? 'Delivered' : 'Not delivered';
  return { text, ok: delivered };
}
