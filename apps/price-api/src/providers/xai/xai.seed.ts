// GENERATED from litegen's models/*.yaml by `npm run coverage:fix`: each
// model at its default request's price. Edit the catalog, not this file.
import { MediaType, PriceUnit } from '../../common/enums';
import { SeedModel } from '../types';

export const seed: SeedModel[] = [
  {
    id: "xai/grok-imagine-edit-video",
    displayName: "Grok Imagine Edit Video",
    mediaType: MediaType.VIDEO,
    prices: [{ unit: PriceUnit.PER_VIDEO, amountUsd: 0.3 }],
  },
  {
    id: "xai/grok-imagine-extend-video",
    displayName: "Grok Imagine Extend Video",
    mediaType: MediaType.VIDEO,
    prices: [{ unit: PriceUnit.PER_VIDEO, amountUsd: 0.35 }],
  },
  {
    id: "xai/grok-imagine-image",
    displayName: "Grok Imagine Image",
    mediaType: MediaType.IMAGE,
    prices: [{ unit: PriceUnit.PER_IMAGE, amountUsd: 0.02 }],
  },
  {
    id: "xai/grok-imagine-image-2.0",
    displayName: "Grok Imagine Image 2.0",
    mediaType: MediaType.IMAGE,
    prices: [{ unit: PriceUnit.PER_IMAGE, amountUsd: 0.04 }],
  },
  {
    id: "xai/grok-imagine-video",
    displayName: "Grok Imagine Video",
    mediaType: MediaType.VIDEO,
    prices: [{ unit: PriceUnit.PER_VIDEO, amountUsd: 0.4 }],
  },
  {
    id: "xai/grok-imagine-video-1.5",
    displayName: "Grok Imagine Video 1.5",
    mediaType: MediaType.VIDEO,
    prices: [{ unit: PriceUnit.PER_VIDEO, amountUsd: 0.64 }],
  },
  {
    id: "xai/grok-imagine-video-1.5-lite",
    displayName: "Grok Imagine Video 1.5 Lite",
    mediaType: MediaType.VIDEO,
    prices: [{ unit: PriceUnit.PER_VIDEO, amountUsd: 0.16 }],
  },
];
