// One request to the API as code to copy: what a new key's banner, the first
// steps, Connect and a model's panel show. Kept free of React so it is
// unit-tested.
import type { ModelInfo } from '@litegen/sdk';
import { TESTS } from './model-list';

/** A request to a route of the API. */
export interface Call {
  /** Where the API is (`useApiAddress`). */
  address: string;
  /** The key itself, while it is on screen. Without it the code reads it from `LITEGEN_API_KEY`. */
  apiKey?: string;
  /** From the address on: `/v1/images/generations`. */
  route: string;
  body: Record<string, unknown>;
}

/** The request as one command. */
export function curl({ address, apiKey, route, body }: Call): string {
  return [
    `curl -sS ${address}${route} \\`,
    `  -H "Authorization: Bearer ${apiKey ?? '$LITEGEN_API_KEY'}" \\`,
    '  -H "Content-Type: application/json" \\',
    `  -d '${JSON.stringify(body).replaceAll("'", String.raw`'\''`)}'`,
  ].join('\n');
}

export type SampleId = 'curl' | 'typescript' | 'python' | 'openai';

export interface Sample {
  id: SampleId;
  label: string;
  code: string;
  /** What to know before running it, and the page that says more. */
  note: string;
  guide?: { label: string; href: string };
}

const SDKS = 'https://github.com/visgotti/litegen/tree/main/sdks';
const PROMPT = 'a red fox in the snow';

/** A picture from words, in each way to ask for one. */
export function imageSamples({ address, model, apiKey }: { address: string; model: string; apiKey?: string }): Sample[] {
  const inPython = apiKey ? `"${apiKey}"` : 'os.environ["LITEGEN_API_KEY"]';
  const python = (...lines: string[]) => [...(apiKey ? [] : ['import os']), ...lines].join('\n');
  return [
    {
      id: 'curl',
      label: 'curl',
      code: `${curl({ address, apiKey, route: '/v1/images/generations', body: { model, prompt: PROMPT } })} | cut -c 1-400`,
      note: 'data[0].url in the answer opens the picture. The file itself stands beside it as b64_json, which is long: this shows the first 400 characters.',
    },
    {
      id: 'typescript',
      label: 'TypeScript',
      code: [
        "import { LiteGenClient } from '@litegen/sdk';",
        '',
        `const litegen = new LiteGenClient({ baseUrl: '${address}', apiKey: ${apiKey ? `'${apiKey}'` : 'process.env.LITEGEN_API_KEY'} });`,
        `const image = await litegen.images.generate({ model: '${model}', prompt: '${PROMPT}' });`,
        'console.log(image.data[0].url);',
      ].join('\n'),
      note: 'With LiteGen’s own SDK, for pictures, video and 3D.',
      guide: { label: 'Install it', href: `${SDKS}/typescript#install` },
    },
    {
      id: 'python',
      label: 'Python',
      code: python(
        'from litegen import LiteGenClient',
        '',
        `client = LiteGenClient(base_url="${address}", api_key=${inPython})`,
        `image = client.images.generate(model="${model}", prompt="${PROMPT}")`,
        'print(image["data"][0]["url"])',
      ),
      note: 'With LiteGen’s own SDK, for pictures, video and 3D.',
      guide: { label: 'Install it', href: `${SDKS}/python#install` },
    },
    {
      id: 'openai',
      label: 'OpenAI’s SDK',
      code: python(
        'from openai import OpenAI',
        '',
        `client = OpenAI(base_url="${address}/v1", api_key=${inPython})`,
        `image = client.images.generate(model="${model}", prompt="${PROMPT}")`,
        'print(image.data[0].url)',
      ),
      note: 'Code that makes pictures with OpenAI’s SDK works here as it is: change the address, the key and the model.',
    },
  ];
}

/** The model the documents use in their examples. */
export const EXAMPLE_MODEL = 'openai/gpt-image-2.6-flare';

/** What the mock makes without a vendor: a picture one can look at. */
const MOCK_MODEL = 'mock/visual-image-gen';

/**
 * The model a sample asks for: one that makes a picture from words here, now.
 * A vendor's before the mock's, the documents' own before the cheapest.
 * Undefined where none does.
 */
export function sampleModel(models: readonly ModelInfo[] | undefined): string | undefined {
  const price = (m: ModelInfo) => m.pricing?.base_cost_usd ?? Infinity;
  const makes = (models ?? [])
    .filter(m => m.is_available && m.status === 'active' && m.media_type === 'image' && m.capabilities.supports_text_to_image && m.capabilities.task === 'generate')
    .sort((a, b) => price(a) - price(b));
  const named = (id: string) => makes.find(m => m.id === id);
  return (named(EXAMPLE_MODEL) ?? makes.find(m => m.provider !== TESTS) ?? named(MOCK_MODEL) ?? makes[0])?.id;
}
