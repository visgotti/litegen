import { fileNameOf, type ResultFile } from '../components/result-file';
import type { ResultTileState } from './types';

/** What a Compare tile made, as it is opened, saved and linked to: the picture, the clip, or of a 3D result's files the mesh. */
export function fileOfTile({ modelId, id, url, b64_json, content_type, expires_at, assets }: ResultTileState): ResultFile {
  const index = Math.max(0, assets?.findIndex(a => a.url === url) ?? 0);
  return {
    url, b64: b64_json, mime: content_type, until: expires_at, name: fileNameOf({ model: modelId, id, url }), place: id ? { generationId: id, index } : undefined,
  };
}
