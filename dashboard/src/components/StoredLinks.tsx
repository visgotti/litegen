import { useLoad } from '../hooks/useLoad';
import { client } from '../sdk-client';
import ResultFacts from './ResultFacts';
import ResultLinks from './ResultLinks';
import { filesDeleted, keptUntil } from './generation-output';
import { orNull } from './limits';
import { storedFile } from './result-file';

/** Under what the log shows of a result, which may be a copy that was cut: the links of the file its generation keeps, where there is one, and until when. */
export default function StoredLinks({ id, testid }: { id: string; testid: string }) {
  const { data: generation } = useLoad(id, signal => orNull(client.generations.get(id, signal)));
  const file = generation && !filesDeleted(generation) ? storedFile(generation) : null;
  return file && <><ResultLinks file={file} testid={testid} /><ResultFacts keptUntil={keptUntil(generation!)} /></>;
}
