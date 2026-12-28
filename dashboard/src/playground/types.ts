import type { ModelInfo, ParamSpec, ImageGenerationRequest, Model3dGenerationRequest, Model3dAsset, VideoGenerationRequest } from '@litegen/sdk';

/** What Single and Compare are given: the models offered here, and the prompt, which is both modes' own. */
export interface ModeProps {
  models: ModelInfo[];
  prompt: string;
  onPrompt: (prompt: string) => void;
}

/** A request to begin with, as it was sent, and the names of the files in it, by upload id. */
export interface Start {
  body: Record<string, unknown>;
  files?: Record<string, string>;
}

/** What a model makes, by the route that makes it. A segmentation answers masks, at one of its own (`RunKind`). */
export type MediaKind = 'image' | 'video' | 'model3d';

/** One row in the unified parameter panel. */
export interface MergedParam {
  name: string;        // API param key, e.g. "size", "style", "steps"
  spec: ParamSpec;     // merged/representative spec used to render one control
  models: string[];    // model ids that declare this param
  /** No value is in all their lists or ranges, so there is none to offer: each model keeps its own default. */
  apart?: boolean;
  /** Left alone, it isn't the same for all of them: their defaults differ, and the spec carries none. */
  mixed?: boolean;
}

/** Values the user has set in the unified panel. */
export interface SharedFormState {
  prompt: string;
  /** How many images of each image model, as typed (`fanOutJobs` reads it). */
  n: string;
  strict: boolean;
  seed: string;                        // "" = random
  /**
   * Only the params the user has actually set, keyed by MergedParam.name. An
   * untouched param is absent and is never sent, so each model applies its
   * own default — a value the client invented (an int's minimum, an enum's
   * first member) would silently override it.
   */
  params: Record<string, unknown>;
  /** Reference images, each tagged with the role it fills. */
  refs: RefEntry[];
  /** Raw text per provider-passthrough key (`extra`); parsed at send time. */
  extra: Record<string, string>;
}

/**
 * One reference image. A `url` is fetched by the server; an `upload` is a file
 * of this computer, sent once and named by its id from then on (`value` is ''
 * until it has arrived); a `generation` is one litegen made, in a request that
 * named it so; `base64` carries the image itself, for an endpoint that takes
 * nothing else.
 */
export interface RefEntry {
  id: string;                          // stable React key
  role: string;                        // e.g. "init", "view-front"
  type: 'url' | 'upload' | 'generation' | 'base64';
  value: string;
  /** The file's name. */
  name?: string;
  /** The file itself, to show: litegen gives an upload back to nobody. */
  preview?: string;
  /** A `keyframe` reference's time in seconds from the clip's start, as typed. */
  time_s?: string;
}

/** One reference-image role across the selected models. */
export interface MergedRole {
  role: string;
  /** The strictest per-model cap: no selected model is sent more than it accepts. */
  maxCount: number;
  /** The most any requiring model needs. */
  minCount: number;
  /** Models that declare the role. */
  models: string[];
  /** Models that will reject the request without enough images in this role. */
  requiredBy: string[];
  /** The endpoint takes the image itself, neither an upload's id nor a URL (a segmentation's). */
  inline?: boolean;
}

/** One provider-passthrough key (`extra_allowlist`) across the selected models. */
export interface MergedExtra {
  key: string;
  models: string[];
  /** The vendor's type for it (`extra_params`), from the first model that types it. */
  spec?: ParamSpec;
}

/** One request of a Compare run, as its tile is told apart: `${modelId}#${index}`. */
export interface CompareJob {
  key: string;
  modelId: string;
  index: number;
  mediaType: MediaKind;
  request: ImageGenerationRequest | VideoGenerationRequest | Model3dGenerationRequest;
}

/** `polling` is distinct from `running`: the request has been ACCEPTED and we
 *  are now waiting on a server-side job, so the tile can show real progress. */
export type TileStatus = 'queued' | 'running' | 'polling' | 'done' | 'error';

/** What a finished request made. */
export interface TileResult {
  /** The generation's id. */
  id?: string;
  b64_json?: string | null;
  /** What `b64_json` holds. */
  content_type?: string;
  /** The picture's, the clip's or the mesh's file. */
  url?: string | null;
  /** When `url` stops working, if it is a signed link. */
  expires_at?: string | null;
  /** 3D only: the re-hosted asset list from the completed job. */
  assets?: Model3dAsset[];
  costUsd?: number;
  /** Until when its files are kept, where LiteGen deletes them by itself. */
  keptUntil?: string;
}

/** One result cell (model × index). */
export interface ResultTileState extends TileResult {
  key: string;                         // `${modelId}#${index}`
  modelId: string;
  index: number;
  status: TileStatus;
  mediaType: MediaKind;
  request: CompareJob['request'];
  /** 0–100, populated while `polling`. */
  progress?: number;
  latencyMs?: number;
  error?: string;
  /** What lax mode (`strict: false`) dropped instead of rejecting. */
  droppedParams?: string[];
}
