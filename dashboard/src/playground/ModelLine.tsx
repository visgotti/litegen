import type { ModelInfo } from '@litegen/sdk';
import { priceOf } from '../components/model-list';

/** One model in a list to pick from: its id, what it makes, and its price. */
export default function ModelLine({ model }: { model: ModelInfo }) {
  return (
    <>
      <span className="pg-picker-id">{model.id}</span>
      <span className="pg-picker-about">{model.media_type === 'model3d' ? '3D' : model.media_type} · {priceOf(model)?.rate ?? 'no price'}</span>
    </>
  );
}
