import type { ModelInfo } from '@litegen/sdk';
import { priceOf } from '../components/model-list';
import { mediaName } from '../components/requests';

/** One model in a list to pick from: its id, what it makes, and its price. */
export default function ModelLine({ model }: { model: ModelInfo }) {
  return (
    <>
      <code>{model.id}</code>
      <span className="muted small">{mediaName(model.media_type)} · {priceOf(model)?.rate ?? 'no price'}</span>
    </>
  );
}
