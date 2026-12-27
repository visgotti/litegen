import { TESTS } from '../components/model-list';
import { client } from '../sdk-client';
import { useAction } from './useAction';

/** Turns the test models on or off, for everybody on the gateway: its operator's to do (`system:config`). `onChange` once it went through. */
export function useTestModels(onChange: () => void) {
  const { busy, error, run } = useAction();
  return {
    busy,
    error,
    turn: async (on: boolean) => {
      if (await run(() => client.admin.providers.patch(TESTS, { enabled: on }), { done: `The test models are ${on ? 'on' : 'off'}` })) onChange();
    },
  };
}
