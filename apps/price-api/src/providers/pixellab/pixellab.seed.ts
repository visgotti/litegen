// GENERATED from litegen's models/*.yaml by `npm run coverage:fix`: each
// model at its default request's price. Edit the catalog, not this file.
import { MediaType, PriceUnit } from '../../common/enums';
import { SeedModel } from '../types';

export const seed: SeedModel[] = [
  {
    id: "pixellab/bitforge",
    displayName: "PixelLab Bitforge",
    mediaType: MediaType.IMAGE,
    prices: [{ unit: PriceUnit.PER_IMAGE, amountUsd: 0.00716 }],
  },
  {
    id: "pixellab/image-to-pixelart",
    displayName: "PixelLab Image to Pixel Art",
    mediaType: MediaType.IMAGE,
    prices: [{ unit: PriceUnit.PER_IMAGE, amountUsd: 0.01164 }],
  },
  {
    id: "pixellab/inpaint",
    displayName: "PixelLab Inpaint",
    mediaType: MediaType.IMAGE,
    prices: [{ unit: PriceUnit.PER_IMAGE, amountUsd: 0.01122 }],
  },
  {
    id: "pixellab/pixen",
    displayName: "PixelLab Pixen",
    mediaType: MediaType.IMAGE,
    prices: [{ unit: PriceUnit.PER_IMAGE, amountUsd: 0.00718 }],
  },
  {
    id: "pixellab/pixflux",
    displayName: "PixelLab Pixflux",
    mediaType: MediaType.IMAGE,
    prices: [{ unit: PriceUnit.PER_IMAGE, amountUsd: 0.00793 }],
  },
  {
    id: "pixellab/remove-background",
    displayName: "PixelLab Remove Background",
    mediaType: MediaType.IMAGE,
    prices: [{ unit: PriceUnit.PER_IMAGE, amountUsd: 0.00593 }],
  },
];
