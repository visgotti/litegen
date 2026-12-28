/**
 * The commands and programs the site shows to be copied; none is translated.
 * No import here, so that scripts/samples.test.mjs reads the file as it is: it
 * holds the models named to the catalog, and the rest to the repository.
 */

/** The models the samples ask for: today's, with no end announced. */
export const SAMPLE_IMAGE_MODEL = 'openai/gpt-image-2.6-flare';
const SAMPLE_VIDEO_MODEL = 'runway/gen4.5';
const SAMPLE_3D_MODEL = 'fal/hyper3d-rodin';

/** litegen's own test model, for who has no vendor's key yet. */
export const TEST_MODEL = 'mock/visual-image-gen';

/**
 * Quickstart, first step: a server on this computer. No key may stand here: it
 * would be the key of everybody who copies the lines. Each makes its own, as in
 * the README, which has the same lines.
 */
export const QUICKSTART_RUN = `git clone https://github.com/visgotti/litegen.git && cd litegen
[ -e .env ] || (umask 077; sed -e "s|^LITEGEN__MASTER_KEY=.*|LITEGEN__MASTER_KEY=$(openssl rand -hex 32)|" \\
  -e "s|^LITEGEN__SECRETS_KEY=.*|LITEGEN__SECRETS_KEY=$(openssl rand -base64 32)|" .env.example > .env)
docker compose up -d`;

/** Quickstart, second step: a picture from it, the README's too. */
export const QUICKSTART_CALL = `export LITEGEN_API_KEY=$(sed -n 's/^LITEGEN__MASTER_KEY=//p' .env)
curl -sS http://localhost:4000/v1/images/generations \\
  -H "Authorization: Bearer $LITEGEN_API_KEY" -H "Content-Type: application/json" \\
  -d '{"model": "${TEST_MODEL}", "prompt": "a red fox in the snow"}' | cut -c 1-400`;

/**
 * How to get the SDKs. Neither is on npm or PyPI yet, so these take them from
 * the repository; `litegen` on PyPI is somebody else's. The TypeScript one is
 * packed first: of its folder npm would install what it is built with as well.
 */
export const SDK_TS_INSTALL = `git clone --depth 1 https://github.com/visgotti/litegen
(cd litegen/sdks/typescript && npm ci && npm run build && npm pack)
npm install ./litegen/sdks/typescript/litegen-sdk-0.1.0.tgz`;

export const SDK_PY_INSTALL = `pip install "litegen-sdk @ git+https://github.com/visgotti/litegen#subdirectory=sdks/python"`;

export const SDK_TS_CODE = `import { LiteGenClient } from '@litegen/sdk';

const client = new LiteGenClient({
  baseUrl: process.env.LITEGEN_BASE_URL ?? 'http://localhost:4000',
  apiKey: process.env.LITEGEN_API_KEY,
});

// Image: the answer holds it
const image = await client.images.generate({
  prompt: 'a red panda coding at a desk, cinematic lighting',
  model: '${SAMPLE_IMAGE_MODEL}',
  size: '1024x1024',
});
console.log(image.data[0]?.url);

// Video: a job, submitted and polled until it has finished
const video = await client.videos.generate({
  prompt: 'a timelapse of clouds drifting over a city',
  model: '${SAMPLE_VIDEO_MODEL}',
  duration_seconds: 5,
});
console.log(video.status, video.video_url ?? video.error);

// 3D: a job too, in the file formats you name. Or watch one as it runs:
for await (const update of client.models3d.generate({
  prompt: 'a weathered bronze statue of a fox',
  model: '${SAMPLE_3D_MODEL}',
  output_formats: ['glb', 'usdz'],
})) {
  console.log(update.status, update.progress);
}`;

export const SDK_PY_CODE = `from litegen import LiteGenClient

client = LiteGenClient(
    base_url="http://localhost:4000",
    api_key="sk_live_...",
)

# Image: the answer holds it
image = client.images.generate(
    prompt="a red panda coding at a desk, cinematic lighting",
    model="${SAMPLE_IMAGE_MODEL}",
    size="1024x1024",
)
print(image["data"][0]["url"])

# Video: a job, submitted and polled until it has finished
video = client.videos.generate(
    prompt="a timelapse of clouds drifting over a city",
    model="${SAMPLE_VIDEO_MODEL}",
    duration_seconds=5,
).result()
print(video["status"], video.get("video_url") or video.get("error"))

# 3D: a job too, in the file formats you name. Or watch one as it runs:
for update in client.models3d.generate(
    prompt="a weathered bronze statue of a fox",
    model="${SAMPLE_3D_MODEL}",
    output_formats=["glb", "usdz"],
):
    print(update["status"], update["progress"])`;
