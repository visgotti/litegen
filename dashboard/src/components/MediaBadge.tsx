import { mediaName } from './requests';

/** What a model makes, in its colour: "image", "video", "3D". */
export default function MediaBadge({ type }: { type: string }) {
  return <span className={`badge ${type}`}>{mediaName(type)}</span>;
}
