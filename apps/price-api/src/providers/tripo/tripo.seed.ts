// GENERATED from litegen's models/*.yaml by `npm run coverage:fix`: each
// model at its default request's price. Edit the catalog, not this file.
import { MediaType, PriceUnit } from '../../common/enums';
import { SeedModel } from '../types';

export const seed: SeedModel[] = [
  {
    id: "tripo/animate",
    displayName: "Tripo Animation Retarget",
    mediaType: MediaType.MODEL_3D,
    prices: [{ unit: PriceUnit.PER_REQUEST, amountUsd: 0.1 }],
  },
  {
    id: "tripo/h3.1",
    displayName: "Tripo H3.1",
    mediaType: MediaType.MODEL_3D,
    prices: [{ unit: PriceUnit.PER_REQUEST, amountUsd: 0.2 }],
  },
  {
    id: "tripo/h3.5",
    displayName: "Tripo H3.5",
    mediaType: MediaType.MODEL_3D,
    prices: [{ unit: PriceUnit.PER_REQUEST, amountUsd: 0.4 }],
  },
  {
    id: "tripo/multiview",
    displayName: "Tripo Image to Multiview",
    mediaType: MediaType.IMAGE,
    prices: [{ unit: PriceUnit.PER_IMAGE, amountUsd: 0.1 }],
  },
  {
    id: "tripo/p1",
    displayName: "Tripo P1",
    mediaType: MediaType.MODEL_3D,
    prices: [{ unit: PriceUnit.PER_REQUEST, amountUsd: 0.4 }],
  },
  {
    id: "tripo/p2",
    displayName: "Tripo P2",
    mediaType: MediaType.MODEL_3D,
    prices: [{ unit: PriceUnit.PER_REQUEST, amountUsd: 1.1 }],
  },
  {
    id: "tripo/rig",
    displayName: "Tripo Auto Rig",
    mediaType: MediaType.MODEL_3D,
    prices: [{ unit: PriceUnit.PER_REQUEST, amountUsd: 0.25 }],
  },
  {
    id: "tripo/texture",
    displayName: "Tripo Texture v3.5",
    mediaType: MediaType.MODEL_3D,
    prices: [{ unit: PriceUnit.PER_REQUEST, amountUsd: 0.1 }],
  },
  {
    id: "tripo/texture-s1",
    displayName: "Tripo Texture S1",
    mediaType: MediaType.MODEL_3D,
    prices: [{ unit: PriceUnit.PER_REQUEST, amountUsd: 0.1 }],
  },
];
