// fal.ai — an aggregator (~1,500 endpoints), so "new" is scoped to the model
// families we carry: FLUX, Stable Diffusion / SDXL, Recraft, SAM
// (segmentation), Bria and BiRefNet (background removal), LTX Video, and the 3D families Hyper3D Rodin, TRELLIS,
// Hunyuan3D, Meshy and Tripo, plus AuraFlow (carried until fal removed
// fal-ai/aura-flow, 2026-11-16, so a new AuraFlow endpoint still shows), matched on
// the endpoint id, minus training endpoints (LoRA trainers are not generation
// models). Since 2026-12-23 also the video endpoints of the makers whose models
// fal resells and litegen carries (`VIDEO_FAMILIES`: Seedance, Kling, Veo, Omni
// Flash, Wan, MiniMax, PixVerse, Vidu, Grok Imagine, Muse, Luma, Magi,
// Kandinsky, HeyGen, Mischief), and the image endpoints of the families it
// resells (`IMAGE_FAMILIES`: Nano Banana, GPT Image, Seedream, Ideogram, Muse,
// Grok Imagine, Qwen, Wan, Kling, MAI, H3, Krea, Uni-1, Hunyuan, Vidu, Z-Image,
// HiDream, ERNIE, Topaz, Pixelcut). Sources are fal's public Platform API
// (api.fal.ai/v1/models — no key needed, but unauthenticated calls are
// rate-limited to about ten a minute, so each asks for up to eight endpoints
// and a full run takes over ten minutes):
//  - catalog-1/-2: list mode, which returns every *active* endpoint (deprecated
//    ones drop out) at most 1,000 per page. Two pages cover the catalog today;
//    catalog-2 fails loudly once a third page exists. List order follows
//    popularity, so which page an id lands on churns week to week — these two
//    snapshots are a fixed note, not the id list, to keep "changed" meaningful.
//  - carried-image/-video/-3d: find mode for exactly our endpoint ids with
//    expand=openapi-3.0 — their registry status plus each endpoint's input
//    schema (the typings snapshot). An id the registry no longer knows comes
//    back without metadata and counts as absent (since 2026-11 fal refuses the
//    whole call for it, so the chunk is asked id by id: `findChunk`). Find mode also returns an
//    endpoint fal marks deprecated (status "deprecated": still served, the
//    list mode above drops it), and `deprecated` reports it as such rather
//    than gone; a shutdown date or replacement fal sets on it (`retires_at`,
//    `replacement`) shows in its heading, so it reads as a changed snapshot.
//    That spec is the same document
//    the adapters cite as https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=…
//    (byte-identical for the three 3D endpoints, 2026-10-12), so per-endpoint
//    fetches of it would add calls without adding typings.
// Vendor id = the endpoint id in the URL path. Mapping mirrors
// litegen-core/src/providers/image/fal.rs `resolve_endpoint` and
// `SEGMENT_MODELS`, image/fal/resold.rs `MODELS` (its text, edit and mask
// endpoints), video/fal/models.rs `MODELS` (one entry a row: its text,
// first-frame, two-frame and reference endpoints, or an operation's one) and
// model3d/fal.rs `resolve_spec` (text_to_3d, image_to_3d and multiview_to_3d).
import { openapiExcerpt } from '../extract.mjs';

// Grouped by the adapter that calls them; each group is its own typings
// snapshot (carried-<group>), so adding a model to one medium never moves
// another medium's schemas between snapshot files.
const IMAGE = {
  'fal/flux-pro': 'fal-ai/flux-pro/v1.1',
  // FLUX.1 [pro] variants (2026-11-04). Kontext: text-to-image, one image, several.
  'fal/flux-kontext-pro': ['fal-ai/flux-pro/kontext/text-to-image', 'fal-ai/flux-pro/kontext', 'fal-ai/flux-pro/kontext/multi'],
  'fal/flux-kontext-max': ['fal-ai/flux-pro/kontext/max/text-to-image', 'fal-ai/flux-pro/kontext/max', 'fal-ai/flux-pro/kontext/max/multi'],
  'fal/flux-pro-1.1-ultra': 'fal-ai/flux-pro/v1.1-ultra',
  'fal/flux-pro-1.1-ultra-redux': 'fal-ai/flux-pro/v1.1-ultra/redux',
  'fal/flux-pro-1.1-redux': 'fal-ai/flux-pro/v1.1/redux',
  'fal/flux-pro-fill': 'fal-ai/flux-pro/v1/fill',
  'fal/flux-pro-erase': 'fal-ai/flux-pro/v1/erase',
  'fal/flux-dev': 'fal-ai/flux/dev',
  // FLUX.2 (2026-11-04): each model's text-to-image endpoint and the /edit twin the
  // adapter calls with images.
  'fal/flux-2': ['fal-ai/flux-2', 'fal-ai/flux-2/edit'],
  'fal/flux-2-turbo': ['fal-ai/flux-2/turbo', 'fal-ai/flux-2/turbo/edit'],
  'fal/flux-2-flash': ['fal-ai/flux-2/flash', 'fal-ai/flux-2/flash/edit'],
  'fal/flux-2-pro': ['fal-ai/flux-2-pro', 'fal-ai/flux-2-pro/edit'],
  'fal/flux-2-max': ['fal-ai/flux-2-max', 'fal-ai/flux-2-max/edit'],
  'fal/flux-2-flex': ['fal-ai/flux-2-flex', 'fal-ai/flux-2-flex/edit'],
  'fal/flux-2-pro-outpaint': 'fal-ai/flux-2-pro/outpaint',
  'fal/flux-2-klein-4b': ['fal-ai/flux-2/klein/4b', 'fal-ai/flux-2/klein/4b/edit'],
  'fal/flux-2-klein-9b': ['fal-ai/flux-2/klein/9b', 'fal-ai/flux-2/klein/9b/edit'],
  'fal/flux-2-klein-4b-base': ['fal-ai/flux-2/klein/4b/base', 'fal-ai/flux-2/klein/4b/base/edit'],
  'fal/flux-2-klein-9b-base': ['fal-ai/flux-2/klein/9b/base', 'fal-ai/flux-2/klein/9b/base/edit'],
  // FLUX 3 as fal routes (2026-11-04): text-to-image, and the edit twin the adapter calls with images.
  'fal/flux-3-image': ['blackforestlabs/flux-3/text-to-image', 'blackforestlabs/flux-3/edit-image'],
  'fal/flux-3-image-klein': ['blackforestlabs/flux-3/klein/text-to-image', 'blackforestlabs/flux-3/klein/edit-image'],
  // FLUX 3 Klein base (undistilled), which fal serves only at /lora endpoints; the adapter sends no `loras` (2026-11-04).
  'fal/flux-3-image-klein-base': ['blackforestlabs/flux-3/klein/base/text-to-image/lora', 'blackforestlabs/flux-3/klein/base/edit-image/lora'],
  'fal/flux-schnell': 'fal-ai/flux/schnell',
  'fal/sdxl': 'fal-ai/fast-sdxl',
  // Renamed from fal-ai/recraft-v3 (no longer in the model registry; its page 308-redirects here).
  'fal/recraft-v3': ['fal-ai/recraft/v3/text-to-image', 'fal-ai/recraft/v3/image-to-image'],
  // In the place Recraft V2 had until 2026-12-23, so the chunks below keep their ids.
  'fal/google-virtual-try-on': 'google/virtual-try-on',
  // Recraft V4 and V4.1 (2026-11-04).
  'fal/recraft-v4': 'fal-ai/recraft/v4/text-to-image',
  'fal/recraft-v4-pro': 'fal-ai/recraft/v4/pro/text-to-image',
  'fal/recraft-v4-vector': 'fal-ai/recraft/v4/text-to-vector',
  'fal/recraft-v4-pro-vector': 'fal-ai/recraft/v4/pro/text-to-vector',
  'fal/recraft-v4.1': 'fal-ai/recraft/v4.1/text-to-image',
  'fal/recraft-v4.1-pro': 'fal-ai/recraft/v4.1/pro/text-to-image',
  'fal/recraft-v4.1-vector': 'fal-ai/recraft/v4.1/text-to-vector',
  'fal/recraft-v4.1-pro-vector': 'fal-ai/recraft/v4.1/pro/text-to-vector',
  'fal/recraft-v4.1-utility': 'fal-ai/recraft/v4.1/utility/text-to-image',
  'fal/recraft-v4.1-utility-pro': 'fal-ai/recraft/v4.1/utility/pro/text-to-image',
  'fal/recraft-v4.1-flash': 'recraft/v4.1/flash/text-to-image',
  'fal/recraft-v4-style': 'recraft/v4/style/text-to-image',
  'fal/recraft-v4-style-pro': 'recraft/v4/style/pro/text-to-image',
  'fal/recraft-v4-style-vector': 'recraft/v4/style/text-to-vector',
  'fal/recraft-v4-style-pro-vector': 'recraft/v4/style/pro/text-to-vector',
  'fal/recraft-vectorize': 'fal-ai/recraft/vectorize',
  'fal/recraft-upscale-crisp': 'fal-ai/recraft/upscale/crisp',
  'fal/recraft-upscale-creative': 'fal-ai/recraft/upscale/creative',
  // Segmentation (image/fal.rs `SEGMENT_MODELS`), appended so the chunks above keep their ids.
  'fal/sam-3': 'fal-ai/sam-3/image',
  'fal/sam-3.1': 'fal-ai/sam-3-1/image',
  // Background removal (image/fal.rs `resolve_endpoint`).
  'fal/bria-rmbg-2': 'fal-ai/bria/background/remove',
  'fal/birefnet-v2': 'fal-ai/birefnet/v2',
  // 2026-12-23, appended so the chunks above keep their ids. FLUX 3.1 and its fast mode,
  // each with its edit twin.
  'fal/flux-3.1-image': ['blackforestlabs/flux-3.1/text-to-image', 'blackforestlabs/flux-3.1/edit-image'],
  'fal/flux-3.1-image-fast': ['blackforestlabs/flux-3.1/fast/text-to-image', 'blackforestlabs/flux-3.1/fast/edit-image'],
  'fal/recraft-v4.1-flash-v2': 'recraft/v4.1/flash/v2/text-to-image',
  'fal/recraft-vectorize-pro': 'recraft/vectorize/pro',
  'fal/recraft-remove-background': 'recraft/remove-background',
  'fal/bria-rmbg-3': 'bria/rmbg-3',
  // Bria: FIBO 2.0 and 1.5, and the operations built on them. The eraser is in neither catalog
  // page (fal lists it nowhere, though its registry and docs serve it): find mode alone sees it.
  'fal/bria-fibo-2': 'bria/fibo-2/generate',
  'fal/bria-fibo-2-edit': 'bria/fibo-2/edit',
  'fal/bria-fibo-gen-1.5': 'bria/fibo-gen-1.5/text-to-image',
  'fal/bria-fibo-edit-1.5': 'bria/fibo-edit-1.5/edit',
  'fal/bria-genfill-v2': 'bria/genfill/v2',
  'fal/bria-eraser': 'bria/fibo-edit-1.5/eraser',
  'fal/bria-expand': 'bria/fibo-edit-1.5/expand',
  'fal/bria-replace-background': 'bria/replace-background',
  'fal/bria-increase-resolution': 'bria/increase-resolution',
  'fal/bria-upscale-exact': 'bria/upscale/image/exact',
  'fal/bria-guided-remove-background': 'bria/guided-remove-background',
  'fal/bria-extract-object': 'bria/extract-object',
  'fal/bria-virtual-try-on': 'bria/fibo-edit-1.5/virtual-try-on',
  'fal/bria-product-holding': 'bria/fibo-edit-1.5/product-holding',
  'fal/flux-pro-vto': 'fal-ai/flux-pro/v1/vto',
  // The image models other vendors make and fal resells (2026-12-23): each a text-to-image
  // endpoint and the edit endpoint the adapter calls with images (image/fal/resold.rs `MODELS`).
  'fal/nano-banana-3': ['google/nano-banana-3', 'google/nano-banana-3/edit'],
  'fal/nano-banana-2.1': ['google/nano-banana-2.1', 'google/nano-banana-2.1/edit'],
  'fal/nano-banana-lite': ['google/nano-banana-lite', 'google/nano-banana-lite/edit'],
  'fal/nano-banana-2': ['fal-ai/nano-banana-2', 'fal-ai/nano-banana-2/edit'],
  'fal/nano-banana-pro': ['fal-ai/nano-banana-pro', 'fal-ai/nano-banana-pro/edit'],
  'fal/gpt-image-2.6-sunburst': ['openai/gpt-image-2.6/sunburst/text-to-image', 'openai/gpt-image-2.6/sunburst/edit'],
  'fal/gpt-image-2.6-flare': ['openai/gpt-image-2.6/flare/text-to-image', 'openai/gpt-image-2.6/flare/edit'],
  'fal/gpt-image-2.5-sunburst': ['openai/gpt-image-2.5/sunburst/text-to-image', 'openai/gpt-image-2.5/sunburst/edit'],
  'fal/gpt-image-2.5-flare': ['openai/gpt-image-2.5/flare/text-to-image', 'openai/gpt-image-2.5/flare/edit'],
  'fal/gpt-image-2': ['openai/gpt-image-2', 'openai/gpt-image-2/edit'],
  'fal/seedream-5.5': ['bytedance/seedream/v5.5/text-to-image', 'bytedance/seedream/v5.5/edit'],
  'fal/seedream-5-pro': ['bytedance/seedream/v5/pro/text-to-image', 'bytedance/seedream/v5/pro/edit'],
  'fal/seedream-5-flash': ['bytedance/seedream/v5/flash/text-to-image', 'bytedance/seedream/v5/flash/edit'],
  'fal/seedream-5-lite': ['bytedance/seedream/v5/lite/text-to-image', 'bytedance/seedream/v5/lite/edit'],
  'fal/seedream-4.5': ['fal-ai/bytedance/seedream/v4.5/text-to-image', 'fal-ai/bytedance/seedream/v4.5/edit'],
  'fal/ideogram-4.6': ['ideogram/v4.6', 'ideogram/v4.6/edit'],
  'fal/ideogram-4.5': ['ideogram/v4.5', 'ideogram/v4.5/edit'],
  'fal/muse-image-2': ['meta/muse-image-2', 'meta/muse-image-2/edit'],
  'fal/grok-imagine-image-2.0': ['xai/grok-imagine-image/v2.0/text-to-image', 'xai/grok-imagine-image/v2.0/edit'],
  'fal/grok-imagine-image-quality': ['xai/grok-imagine-image/quality/text-to-image', 'xai/grok-imagine-image/quality/edit'],
  'fal/qwen-image-3': ['alibaba/qwen-image-3/text-to-image', 'alibaba/qwen-image-3/edit'],
  'fal/wan-2.7-image': ['fal-ai/wan/v2.7/text-to-image', 'fal-ai/wan/v2.7/edit'],
  'fal/wan-2.7-image-pro': ['fal-ai/wan/v2.7/pro/text-to-image', 'fal-ai/wan/v2.7/pro/edit'],
  'fal/kling-image-v4': ['kling/v4/text-to-image', 'kling/v4/image-to-image'],
  'fal/kling-image-v3': ['fal-ai/kling-image/v3/text-to-image', 'fal-ai/kling-image/v3/image-to-image'],
  'fal/kling-image-o3': ['fal-ai/kling-image/o3/text-to-image', 'fal-ai/kling-image/o3/image-to-image'],
  'fal/mai-image-2.7': ['microsoft/mai-image-2.7/text-to-image', 'microsoft/mai-image-2.7/edit'],
  'fal/mai-image-2.7-flash': ['microsoft/mai-image-2.7/flash/text-to-image', 'microsoft/mai-image-2.7/flash/edit'],
  'fal/minimax-h3-image': ['minimax/h3-image/text-to-image', 'minimax/h3-image/edit'],
  'fal/minimax-h3-image-highspeed': ['minimax/h3-image/highspeed/text-to-image', 'minimax/h3-image/highspeed/edit'],
  'fal/krea-3': ['krea/v3/text-to-image', 'krea/v3/edit'],
  'fal/krea-2-large': 'krea/v2/large/text-to-image',
  'fal/krea-2-medium': 'krea/v2/medium/text-to-image',
  'fal/krea-2-medium-turbo': 'krea/v2/medium/turbo/text-to-image',
  'fal/luma-uni-1': ['luma/agent/uni-1/v1/text-to-image', 'luma/agent/uni-1/v1/edit'],
  'fal/luma-uni-1-max': ['luma/agent/uni-1/v1/max', 'luma/agent/uni-1/v1/max/edit'],
  'fal/hunyuan-image-3': ['fal-ai/hunyuan-image/v3/instruct/text-to-image', 'fal-ai/hunyuan-image/v3/instruct/edit'],
  'fal/vidu-q2-image': ['fal-ai/vidu/q2/text-to-image', 'fal-ai/vidu/q2/reference-to-image'],
  'fal/qwen-image-2512': 'fal-ai/qwen-image-2512',
  'fal/qwen-image-edit-2511': 'fal-ai/qwen-image-edit-2511',
  'fal/z-image-turbo': ['fal-ai/z-image/turbo', 'fal-ai/z-image/turbo/image-to-image', 'fal-ai/z-image/turbo/inpaint'],
  'fal/hidream-o1-image': ['fal-ai/hidream-o1-image', 'fal-ai/hidream-o1-image/edit'],
  'fal/hidream-o1-image-dev': ['fal-ai/hidream-o1-image/dev', 'fal-ai/hidream-o1-image/dev/edit'],
  'fal/ernie-image': 'fal-ai/ernie-image',
  'fal/ernie-image-turbo': 'fal-ai/ernie-image/turbo',
  'fal/kling-image-v4-long': 'kling/v4/long-image',
  'fal/ideogram-vector': 'ideogram/vector/text-to-vector',
  'fal/ideogram-vectorize': 'ideogram/vector/image-to-vector',
  'fal/krea-2-turbo': ['fal-ai/krea-2/turbo', 'fal-ai/krea-2/turbo/style'],
  'fal/z-image-base': 'fal-ai/z-image/base',
  // Operations on one image, and the two cutouts and the segmenter image/fal.rs names itself.
  'fal/nano-banana-3-upscale': 'google/nano-banana-3/upsample',
  'fal/nano-banana-3-segment': 'google/nano-banana-3/segment',
  'fal/topaz-upscale-precision': 'topaz/upscale/image/precision',
  'fal/topaz-upscale-generative': 'topaz/upscale/image/generative',
  'fal/topaz-upscale-creative': 'topaz/upscale/image/creative',
  'fal/topaz-upscale-transparent': 'topaz/upscale/image/transparent',
  'fal/ideogram-object-removal': 'fal-ai/ideogram/object-removal',
  'fal/ideogram-remove-background': 'fal-ai/ideogram/remove-background',
  'fal/ideogram-replace-background': 'fal-ai/ideogram/v3/replace-background',
  'fal/pixelcut-remove-background': 'pixelcut/background-removal',
  'fal/pixelcut-expand': 'pixelcut/expand',
};
const VIDEO = {
  'fal/video': ['fal-ai/ltx-video', 'fal-ai/ltx-video/image-to-video'],
  'fal/ltx-2.3': ['fal-ai/ltx-2.3/text-to-video', 'fal-ai/ltx-2.3/image-to-video'],
  // FLUX 3 video (2026-11-04): each row reaches text-to-video, image-to-video, the
  // first-last frame endpoint (Max: image-to-video's end_image_url) and keyframes.
  'fal/flux-3-video': ['blackforestlabs/flux-3/text-to-video', 'blackforestlabs/flux-3/image-to-video', 'blackforestlabs/flux-3/first-last-frame-to-video', 'blackforestlabs/flux-3/keyframes-to-video'],
  'fal/flux-3-video-draft': ['blackforestlabs/flux-3/text-to-video/draft', 'blackforestlabs/flux-3/image-to-video/draft', 'blackforestlabs/flux-3/first-last-frame-to-video/draft', 'blackforestlabs/flux-3/keyframes-to-video/draft'],
  'fal/flux-3-max-video': ['blackforestlabs/flux-3-max/text-to-video', 'blackforestlabs/flux-3-max/image-to-video', 'blackforestlabs/flux-3-max/keyframes-to-video'],
  // 2026-12-23. FLUX 3.1: text, a first frame, or reference images.
  'fal/flux-3.1-video': ['blackforestlabs/flux-3.1/text-to-video', 'blackforestlabs/flux-3.1/image-to-video', 'blackforestlabs/flux-3.1/reference-to-video'],
  'fal/flux-3.1-video-fast': ['blackforestlabs/flux-3.1/fast/text-to-video', 'blackforestlabs/flux-3.1/fast/image-to-video', 'blackforestlabs/flux-3.1/fast/reference-to-video'],
  // Operations on a source clip (litegen's `extend` task).
  'fal/flux-3-extend-video': 'blackforestlabs/flux-3/extend-video',
  'fal/flux-3-extend-video-draft': 'blackforestlabs/flux-3/extend-video/draft',
  // LTX-2.5, the generation after fal/ltx-2.3.
  'fal/ltx-2.5-pro': ['lightricks/ltx-2.5/text-to-video/pro', 'lightricks/ltx-2.5/image-to-video/pro'],
  'fal/ltx-2.5-fast': ['lightricks/ltx-2.5/text-to-video/fast', 'lightricks/ltx-2.5/image-to-video/fast'],
  // The video models other vendors make and fal resells (2026-12-23): each row's text, first-frame, two-frame and
  // reference endpoints, in the order its images choose them (video/fal/models.rs `MODELS`), appended so the chunks
  // above keep their ids.
  'fal/ltx-2.3-quality': ['fal-ai/ltx-2.3-quality/text-to-video', 'fal-ai/ltx-2.3-quality/image-to-video'],
  'fal/seedance-2.6': ['bytedance/seedance-2.6/text-to-video', 'bytedance/seedance-2.6/image-to-video', 'bytedance/seedance-2.6/reference-to-video'],
  'fal/seedance-2.6-flash': ['bytedance/seedance-2.6/flash/text-to-video', 'bytedance/seedance-2.6/flash/image-to-video', 'bytedance/seedance-2.6/flash/reference-to-video'],
  'fal/seedance-2.5': ['bytedance/seedance-2.5/text-to-video', 'bytedance/seedance-2.5/image-to-video', 'bytedance/seedance-2.5/reference-to-video'],
  'fal/seedance-2.5-flash': ['bytedance/seedance-2.5/flash/text-to-video', 'bytedance/seedance-2.5/flash/image-to-video', 'bytedance/seedance-2.5/flash/reference-to-video'],
  'fal/seedance-2.0': ['bytedance/seedance-2.0/text-to-video', 'bytedance/seedance-2.0/image-to-video', 'bytedance/seedance-2.0/reference-to-video'],
  'fal/seedance-2.0-fast': ['bytedance/seedance-2.0/fast/text-to-video', 'bytedance/seedance-2.0/fast/image-to-video', 'bytedance/seedance-2.0/fast/reference-to-video'],
  'fal/seedance-2.0-mini': ['bytedance/seedance-2.0/mini/text-to-video', 'bytedance/seedance-2.0/mini/image-to-video', 'bytedance/seedance-2.0/mini/reference-to-video'],
  'fal/kling-video-v4.5-preview': ['kling/v4.5-preview/text-to-video', 'kling/v4.5-preview/image-to-video', 'kling/v4.5-preview/reference-to-video'],
  'fal/kling-video-v4': ['kling/v4/text-to-video', 'kling/v4/image-to-video', 'kling/v4/reference-to-video'],
  'fal/kling-video-v4-flash': ['kling/v4/flash/text-to-video', 'kling/v4/flash/image-to-video', 'kling/v4/flash/reference-to-video'],
  'fal/kling-video-v3-standard': ['fal-ai/kling-video/v3/standard/text-to-video', 'fal-ai/kling-video/v3/standard/image-to-video'],
  'fal/kling-video-v3-pro': ['fal-ai/kling-video/v3/pro/text-to-video', 'fal-ai/kling-video/v3/pro/image-to-video'],
  'fal/kling-video-v3-4k': ['fal-ai/kling-video/v3/4k/text-to-video', 'fal-ai/kling-video/v3/4k/image-to-video'],
  'fal/kling-video-v3-turbo-standard': ['fal-ai/kling-video/v3/turbo/standard/text-to-video', 'fal-ai/kling-video/v3/turbo/standard/image-to-video'],
  'fal/kling-video-v3-turbo-pro': ['fal-ai/kling-video/v3/turbo/pro/text-to-video', 'fal-ai/kling-video/v3/turbo/pro/image-to-video'],
  'fal/kling-video-o3-standard': ['fal-ai/kling-video/o3/standard/text-to-video', 'fal-ai/kling-video/o3/standard/image-to-video', 'fal-ai/kling-video/o3/standard/reference-to-video'],
  'fal/kling-video-o3-pro': ['fal-ai/kling-video/o3/pro/text-to-video', 'fal-ai/kling-video/o3/pro/image-to-video', 'fal-ai/kling-video/o3/pro/reference-to-video'],
  'fal/kling-video-o3-4k': ['fal-ai/kling-video/o3/4k/text-to-video', 'fal-ai/kling-video/o3/4k/image-to-video', 'fal-ai/kling-video/o3/4k/reference-to-video'],
  'fal/veo-3.1': ['fal-ai/veo3.1', 'fal-ai/veo3.1/image-to-video', 'fal-ai/veo3.1/first-last-frame-to-video', 'fal-ai/veo3.1/reference-to-video'],
  'fal/veo-3.1-fast': ['fal-ai/veo3.1/fast', 'fal-ai/veo3.1/fast/image-to-video', 'fal-ai/veo3.1/fast/first-last-frame-to-video', 'fal-ai/veo3.1/fast/reference-to-video'],
  'fal/veo-3.1-lite': ['fal-ai/veo3.1/lite', 'fal-ai/veo3.1/lite/image-to-video', 'fal-ai/veo3.1/lite/first-last-frame-to-video'],
  'fal/veo-3.1-extend-video': 'fal-ai/veo3.1/extend-video',
  'fal/veo-3.1-fast-extend-video': 'fal-ai/veo3.1/fast/extend-video',
  'fal/gemini-omni-flash-1.2': ['google/gemini-omni-flash/v1.2/text-to-video', 'google/gemini-omni-flash/v1.2/image-to-video'],
  'fal/gemini-omni-flash-1.2-extend-video': 'google/gemini-omni-flash/v1.2/extend',
  'fal/gemini-omni-flash-1.1': ['google/gemini-omni-flash/v1.1/text-to-video', 'google/gemini-omni-flash/v1.1/image-to-video', 'google/gemini-omni-flash/v1.1/reference-to-video'],
  'fal/happy-wan': ['alibaba/happy-wan/text-to-video', 'alibaba/happy-wan/image-to-video', 'alibaba/happy-wan/reference-to-video'],
  'fal/happy-wan-prime': ['alibaba/happy-wan/prime/text-to-video', 'alibaba/happy-wan/prime/image-to-video', 'alibaba/happy-wan/prime/reference-to-video'],
  'fal/wan-3.0': ['alibaba/wan-3.0/text-to-video', 'alibaba/wan-3.0/image-to-video', 'alibaba/wan-3.0/reference-to-video'],
  'fal/wan-3.0-prime': ['alibaba/wan-3.0-prime/text-to-video', 'alibaba/wan-3.0-prime/image-to-video', 'alibaba/wan-3.0-prime/reference-to-video'],
  'fal/happy-horse-1.1': ['alibaba/happy-horse/v1.1/text-to-video', 'alibaba/happy-horse/v1.1/image-to-video', 'alibaba/happy-horse/v1.1/reference-to-video'],
  'fal/wan-2.7-video': ['fal-ai/wan/v2.7/text-to-video', 'fal-ai/wan/v2.7/image-to-video', 'fal-ai/wan/v2.7/reference-to-video'],
  'fal/minimax-h3': ['minimax/h3/text-to-video', 'minimax/h3/image-to-video', 'minimax/h3/reference-to-video'],
  // Its loops have two endpoints more (`Loops::Apart`).
  'fal/minimax-h3-max': [
    'minimax/h3-max/text-to-video', 'minimax/h3-max/image-to-video', 'minimax/h3-max/reference-to-video',
    'minimax/h3-max/text-to-video/loop', 'minimax/h3-max/image-to-video/loop',
  ],
  'fal/minimax-h3-max-turbo': ['minimax/h3-max-turbo/text-to-video', 'minimax/h3-max-turbo/image-to-video', 'minimax/h3-max-turbo/reference-to-video'],
  'fal/minimax-h3-max-turbo-extend-video': 'minimax/h3-max-turbo/extend-video',
  'fal/hailuo-2.3-standard': ['fal-ai/minimax/hailuo-2.3/standard/text-to-video', 'fal-ai/minimax/hailuo-2.3/standard/image-to-video'],
  'fal/hailuo-2.3-pro': ['fal-ai/minimax/hailuo-2.3/pro/text-to-video', 'fal-ai/minimax/hailuo-2.3/pro/image-to-video'],
  'fal/hailuo-2.3-fast-standard': 'fal-ai/minimax/hailuo-2.3-fast/standard/image-to-video',
  'fal/hailuo-2.3-fast-pro': 'fal-ai/minimax/hailuo-2.3-fast/pro/image-to-video',
  'fal/pixverse-v7': ['pixverse/v7/text-to-video', 'pixverse/v7/image-to-video', 'pixverse/v7/reference-to-video'],
  'fal/pixverse-v6': ['fal-ai/pixverse/v6/text-to-video', 'fal-ai/pixverse/v6/image-to-video', 'fal-ai/pixverse/v6/transition'],
  'fal/pixverse-v6-extend-video': 'fal-ai/pixverse/v6/extend',
  'fal/pixverse-v6-max': ['pixverse/v6/max/text-to-video', 'pixverse/v6/max/image-to-video'],
  'fal/pixverse-c1': ['fal-ai/pixverse/c1/text-to-video', 'fal-ai/pixverse/c1/image-to-video', 'fal-ai/pixverse/c1/transition', 'fal-ai/pixverse/c1/reference-to-video'],
  'fal/vidu-q4': ['fal-ai/vidu/q4/image-to-video', 'fal-ai/vidu/q4/reference-to-video'],
  'fal/vidu-q3': ['fal-ai/vidu/q3/text-to-video', 'fal-ai/vidu/q3/image-to-video'],
  'fal/vidu-q3-turbo': ['fal-ai/vidu/q3/text-to-video/turbo', 'fal-ai/vidu/q3/image-to-video/turbo'],
  'fal/vidu-q3-mix': 'fal-ai/vidu/q3/reference-to-video/mix',
  'fal/vidu-q2-extend-video': 'fal-ai/vidu/q2/video-extension/pro',
  'fal/grok-imagine-video-1.5': ['xai/grok-imagine-video/v1.5/text-to-video', 'xai/grok-imagine-video/v1.5/image-to-video', 'xai/grok-imagine-video/v1.5/reference-to-video'],
  'fal/grok-imagine-video-1.5-lite': ['xai/grok-imagine-video/v1.5/lite/text-to-video', 'xai/grok-imagine-video/v1.5/lite/image-to-video'],
  'fal/grok-imagine-video': ['xai/grok-imagine-video/text-to-video', 'xai/grok-imagine-video/image-to-video', 'xai/grok-imagine-video/reference-to-video'],
  'fal/muse-video-2': ['meta/muse-video-2/text-to-video', 'meta/muse-video-2/image-to-video', 'meta/muse-video-2/reference-to-video'],
  'fal/luma-ray-3.2': ['luma/agent/ray/v3.2/text-to-video', 'luma/agent/ray/v3.2/image-to-video'],
  'fal/luma-ray-3.2-edit-video': 'luma/agent/ray/v3.2/video-to-video',
  'fal/magi-2': ['sand-ai/magi-2/text-to-video', 'sand-ai/magi-2/image-to-video', 'sand-ai/magi-2/reference-to-video'],
  'fal/kandinsky-6-pro': ['fal-ai/kandinsky6-pro/text-to-video', 'fal-ai/kandinsky6-pro/image-to-video'],
  'fal/heygen-video': ['heygen/heygen-video/text-to-video', 'heygen/heygen-video/image-to-video', 'heygen/heygen-video/reference-to-video'],
  'fal/mischief-2': 'tbc/mischief/mischief-2/image-to-video',
  'fal/wan-2.7-edit-video': 'fal-ai/wan/v2.7/edit-video',
  // Clips fal bills by their length, appended 2026-12-23.
  'fal/flux-3-edit-video': 'blackforestlabs/flux-3/edit-video',
  'fal/kling-v4-edit-video': 'kling/v4/video-to-video/edit',
  'fal/kling-v4-flash-edit-video': 'kling/v4/flash/video-to-video',
  'fal/kling-o3-standard-edit-video': 'fal-ai/kling-video/o3/standard/video-to-video/edit',
  'fal/kling-o3-pro-edit-video': 'fal-ai/kling-video/o3/pro/video-to-video/edit',
  'fal/kling-o3-4k-edit-video': 'fal-ai/kling-video/o3/4k/video-to-video/edit',
  'fal/gemini-omni-flash-1.1-edit-video': 'google/gemini-omni-flash/v1.1/edit',
  'fal/gemini-omni-flash-1.2-edit-video': 'google/gemini-omni-flash/v1.2/edit',
  'fal/happy-wan-edit-video': 'alibaba/happy-wan/edit-video',
  'fal/happy-wan-extend-video': 'alibaba/happy-wan/extend-video',
  'fal/happy-wan-prime-edit-video': 'alibaba/happy-wan/prime/edit-video',
  'fal/happy-wan-prime-extend-video': 'alibaba/happy-wan/prime/extend-video',
  'fal/happy-horse-edit-video': 'alibaba/happy-horse/video-edit',
  'fal/grok-imagine-edit-video': 'xai/grok-imagine-video/edit-video',
  'fal/grok-imagine-extend-video': 'xai/grok-imagine-video/extend-video',
  'fal/muse-video-2-extend-video': 'meta/muse-video-2/continue-video',
  'fal/muse-video-2-edit-video': 'meta/muse-video-2/video-to-video',
  'fal/luma-ray-3.2-reframe-video': 'luma/agent/ray/v3.2/reframe',
  'fal/bria-erase-video': 'bria/video/erase/prompt',
  // A window of a clip made again.
  'fal/ltx-2.3-retake-video': 'fal-ai/ltx-2.3/retake-video',
};
const MODEL3D = {
  // One endpoint for both modes: text_to_3d and image_to_3d are both fal-ai/hyper3d/rodin.
  'fal/hyper3d-rodin': 'fal-ai/hyper3d/rodin',
  // Image-to-3D only (text_to_3d is empty): image_url / input_image_url is required.
  'fal/trellis': 'fal-ai/trellis',
  'fal/hunyuan3d-v2': 'fal-ai/hunyuan3d/v2',
  // Multiview only (multiview_to_3d): image_urls, in Tripo's view order.
  'fal/tripo-h3.1-multiview': 'tripo3d/h3.1/multiview-to-3d',
  // One endpoint for both image_to_3d and multiview_to_3d: a field per view.
  'fal/hunyuan3d-v3.1-pro': 'fal-ai/hunyuan-3d/v3.1/pro/image-to-3d',
  // An operation on a mesh (model3d/fal.rs `resolve_operation`): model_url in.
  'fal/meshy-rig': 'fal-ai/meshy/rigging',
  // Read 2026-12-23, appended so the chunk above keeps its ids: each row's text, image
  // and view endpoints, in that order.
  'fal/hunyuan3d-v3.6': ['hunyuan-3d/v3.6/text-to-3d', 'hunyuan-3d/v3.6/image-to-3d'],
  'fal/meshy-v7.5': ['meshy/v7.5/text-to-3d', 'meshy/v7.5/image-to-3d', 'meshy/v7.5/multi-image-to-3d'],
  'fal/meshy-v7.1': ['meshy/v7.1/text-to-3d', 'meshy/v7.1/image-to-3d', 'meshy/v7.1/multi-image-to-3d'],
  'fal/meshy-t3-preview': ['meshy/t3-preview/text-to-3d', 'meshy/t3-preview/image-to-3d'],
  'fal/meshy-t2.5': ['meshy/t2.5/text-to-3d', 'meshy/t2.5/image-to-3d'],
  'fal/meshy-t2': ['meshy/t2/text-to-3d', 'meshy/t2/image-to-3d'],
  'fal/tripo-h3.5': ['tripo3d/h3.5/text-to-3d', 'tripo3d/h3.5/image-to-3d', 'tripo3d/h3.5/multiview-to-3d'],
  'fal/tripo-p2': ['tripo3d/p2/text-to-3d', 'tripo3d/p2/image-to-3d'],
  'fal/tripo-h3.1': ['tripo3d/h3.1/text-to-3d', 'tripo3d/h3.1/image-to-3d'],
  // Image only: fal publishes no price for tripo3d/p1/text-to-3d.
  'fal/tripo-p1': 'tripo3d/p1/image-to-3d',
  'fal/hyper3d-rodin-v2.5': ['fal-ai/hyper3d/rodin/v2.5/text-to-3d', 'fal-ai/hyper3d/rodin/v2.5'],
  'fal/hyper3d-rodin-v2.5-fast': ['fal-ai/hyper3d/rodin/v2.5/text-to-3d/fast', 'fal-ai/hyper3d/rodin/v2.5/fast'],
  'fal/hyper3d-lowpoly': ['hyper3d/lowpoly/text-to-3d', 'hyper3d/lowpoly/image-to-3d'],
  'fal/seed3d-v3': 'bytedance/seed3d/v3',
  'fal/trellis-2': 'fal-ai/trellis-2',
  'fal/hi3d-v3': ['hitem3d/hi3d/v3.0/image-to-3d', 'hitem3d/hi3d/v3.0/multi-view-to-3d'],
  'fal/idol-max': 'speridlabs/idol/max',
  'fal/idol-max-turbo': 'speridlabs/idol/max/turbo',
  // Operations (`resolve_operation`): rigging, and painting a mesh.
  'fal/hyper3d-rig': 'hyper3d/rigging',
  'fal/meshy-v7-retexture': 'meshy/v7/retexture',
  'fal/meshy-n1-retexture': 'meshy/n1/retexture',
  'fal/meshy-v6-lite-retexture': 'meshy/v6-lite/retexture',
  'fal/seed3d-v3-texture': 'bytedance/seed3d/v3/texture',
  'fal/trellis-2-retexture': 'fal-ai/trellis-2/retexture',
  // Remeshing, and splitting into parts: two rows on one endpoint, a kind of split each.
  'fal/hyper3d-lowpoly-remesh': 'hyper3d/lowpoly/mesh-to-3d',
  'fal/hi3d-split': 'hitem3d/hi3d/split',
  'fal/hi3d-character-split': 'hitem3d/hi3d/split',
};
const GROUPS = { image: IMAGE, video: VIDEO, '3d': MODEL3D };
const MODELS = { ...IMAGE, ...VIDEO, ...MODEL3D };

const API = 'https://api.fal.ai/v1/models';
const FAMILIES = /(?:^|[/-])(?:flux|stable-diffusion|sdxl|sd3|recraft|aura-?flow|ltx|hyper3d|rodin|trellis|hunyuan-?3d|meshy|tripo|sam|bria|birefnet)/;

const isTraining = (m) => m.metadata?.category === 'training' || m.metadata?.kind === 'training';
// Every 3D endpoint is in scope whatever its family is called: fal adds 3D
// vendors faster than a name list can follow (fal audit F31, 2026-10-30).
const THREE_D_CATEGORIES = new Set(['image-to-3d', 'text-to-3d', '3d-to-3d']);
// The makers whose video models fal resells and litegen carries (2026-12-23): any new video endpoint of theirs shows,
// so a new version does too. Their image, audio and other endpoints are other scopes.
const VIDEO_CATEGORIES = new Set(['text-to-video', 'image-to-video', 'video-to-video']);
const VIDEO_FAMILIES =
  /(?:^|[/-])(?:seedance|kling|veo-?\d|gemini-omni|happy-wan|happy-horse|wan(?=[-/])|minimax|pixverse|vidu|grok-imagine-video|muse-video|luma|magi|kandinsky|heygen-video|mischief)/;
const isResoldVideo = (m) => VIDEO_CATEGORIES.has(m.metadata?.category) && VIDEO_FAMILIES.test(m.endpoint_id);
// The makers whose image models fal resells and litegen carries (2026-12-23), by the name they publish under and by the
// families fal keeps under fal-ai/, among fal's image endpoints alone: the same names serve video too. Any new image
// endpoint of theirs shows, whatever the next version is called.
const IMAGE_CATEGORIES = new Set(['text-to-image', 'image-to-image']);
const IMAGE_FAMILIES =
  /^(?:google|openai|bytedance|ideogram|meta|xai|alibaba|kling|microsoft|minimax|krea|luma|topaz|pixelcut|baidu)\/|(?:^|[/-])(?:nano-banana|gemini-\d|gpt-image|seedream|ideogram|muse-image|grok-imagine-image|qwen-image|wan(?=[-/])|kling|mai-image|minimax|krea|uni-\d|hunyuan-image|vidu|z-image|hidream|ernie-image|topaz|pixelcut)/;
const isResoldImage = (m) => IMAGE_CATEGORIES.has(m.metadata?.category) && IMAGE_FAMILIES.test(m.endpoint_id);
const inScope = (m) => FAMILIES.test(m.endpoint_id) || THREE_D_CATEGORIES.has(m.metadata?.category) || isResoldVideo(m) || isResoldImage(m);

function catalogIds(page, { last }) {
  if (!Array.isArray(page.models)) throw new Error('response has no `models` array');
  if (page.models.length === 0) throw new Error('empty catalog page — the catalog shrank below this page; drop the source');
  if (last && page.has_more) throw new Error('the catalog outgrew the pages this definition fetches — add a source with the next cursor');
  return page.models.filter((m) => inScope(m) && !isTraining(m)).map((m) => m.endpoint_id);
}

const CATALOG_NOTE =
  "# ids from this page are compared as a union with the other catalog page; the page split follows fal's popularity order, so it is not snapshotted\n";

// At most 8 ids per find-mode call (the API caps at 10 and drops the excess;
// an explicit limit above 10 with expand=openapi-3.0 is a 400). A group that
// outgrows a chunk continues in carried-<group>-2, -3, ….
const CARRIED_CHUNK = 8;
const carriedChunks = Object.entries(GROUPS).flatMap(([group, models]) => {
  const ids = Object.values(models).flat();
  return Array.from({ length: Math.ceil(ids.length / CARRIED_CHUNK) }, (_, i) => ({
    key: `carried-${group}${i === 0 ? '' : `-${i + 1}`}`,
    ids: ids.slice(i * CARRIED_CHUNK, (i + 1) * CARRIED_CHUNK),
  }));
});

// Carried endpoints whose Platform API spec is written for an alias id. For
// fal-ai/flux-2 the registry entry is active with model_url
// https://fal.run/fal-ai/flux-2 (and fal.ai's per-endpoint queue spec uses
// /fal-ai/flux-2), but the expand=openapi-3.0 spec it returns is titled for
// fal-ai/flux-2-dev, with paths under /fal-ai/flux-2-dev (seen 2026-09-11). The
// alias is listed explicitly so any other spec/path mismatch still fails.
// The resold video models' specs are written for another path, the same one for each of a model's endpoints but
// Omni's text-to-video and Wan 2.7's. Input schemas identical to the queue specs the adapter cites (all 148 endpoints
// compared, 2026-12-23). The first prefix that fits an id is its own.
const VIDEO_SPECS = [
  ['google/gemini-omni-flash/v1.2/text-to-video', 'fal-ai/gemini-omni-1.2-flash'],
  ['google/gemini-omni-flash/v1.1/text-to-video', 'fal-ai/gemini-omni-1.1-flash'],
  ['google/gemini-omni-flash/v1.2/', 'fal-ai/gemini-omni-1.2-flash/'],
  ['google/gemini-omni-flash/v1.1/', 'fal-ai/gemini-omni-1.1-flash/'],
  ['fal-ai/wan/v2.7/text-to-video', 'fal-ai/wan-27-t2v/text-to-video'],
  ['fal-ai/wan/v2.7/image-to-video', 'fal-ai/wan-27-i2v'],
  ['fal-ai/wan/v2.7/reference-to-video', 'fal-ai/wan-27-r2v'],
  ['fal-ai/wan/v2.7/edit-video', 'fal-ai/wan-27-video-edit'],
  ['bytedance/seedance-2.0/', 'fal-ai/seedance-2/'],
  ['bytedance/seedance-', 'fal-ai/seedance-'],
  ['kling/', 'fal-ai/kling-video/'],
  ['alibaba/happy-wan/', 'fal-ai/happy-wan/'],
  ['alibaba/wan-3.0-prime/', 'fal-ai/wan-3-prime/'],
  ['alibaba/wan-3.0/', 'fal-ai/wan-3/'],
  ['alibaba/happy-horse/v1.1/', 'fal-ai/happy-horse-1.5/'],
  ['minimax/h3-max-turbo/', 'fal-ai/minimax-h3-turbo/max-turbo/'],
  ['minimax/h3-max/', 'fal-ai/minimax-h3-turbo/'],
  ['minimax/h3/', 'fal-ai/minimax_h3/'],
  ['pixverse/v6/max/', 'fal-ai/pixverse/v6-max/'],
  ['pixverse/', 'fal-ai/pixverse/'],
  ['xai/grok-imagine-video/', 'fal-ai/xai/'],
  ['meta/muse-video-2/', 'fal-ai/marble-dune/'],
  ['luma/agent/', 'fal-ai/luma-agent/'],
  ['sand-ai/', 'fal-ai/'],
  ['heygen/', 'fal-ai/'],
  ['tbc/', 'TBC/'],
];
const videoSpec = (id) => {
  const [from, to] = VIDEO_SPECS.find(([prefix]) => id.startsWith(prefix)) ?? ['', ''];
  return to + id.slice(from.length);
};
// The resold image models' specs are written for other paths too, most of them the same one under fal-ai/. Input schemas
// identical to the queue specs the adapter cites (all 102 endpoints compared, 2026-12-23). The first prefix that fits an id
// is its own.
const IMAGE_SPECS = [
  ['google/nano-banana-', 'fal-ai/nano-banana-'],
  ['google/virtual-try-on', 'fal-ai/google-virtual-try-on'],
  ['openai/gpt-image-2.6/sunburst/text-to-image', 'fal-ai/gpt-image-2.6-sunburst'],
  ['openai/gpt-image-2.6/flare/text-to-image', 'fal-ai/gpt-image-2.6-flare'],
  ['openai/gpt-image-2.5/sunburst/text-to-image', 'fal-ai/gpt-image-2.5-sunburst'],
  ['openai/gpt-image-2.5/flare/text-to-image', 'fal-ai/gpt-image-2.5-flare'],
  ['openai/gpt-image-2.6/', 'fal-ai/gpt-image-2.6-'],
  ['openai/gpt-image-2.5/', 'fal-ai/gpt-image-2.5-'],
  ['openai/', 'fal-ai/'],
  ['bytedance/seedream/v5.5/', 'fal-ai/seedream-5-pro/v5.5/'],
  ['bytedance/seedream/v5/pro/', 'fal-ai/seedream-5-pro/'],
  ['bytedance/seedream/v5/flash/', 'fal-ai/seedream-5-pro/flash/'],
  ['meta/muse-image-2', 'fal-ai/linen-orchard'],
  ['xai/grok-imagine-image/v2.0/', 'fal-ai/xai/v2/'],
  ['xai/grok-imagine-image/', 'fal-ai/xai/'],
  ['alibaba/', 'fal-ai/'],
  ['fal-ai/wan/v2.7/', 'fal-ai/wan-27-image/'],
  ['kling/v4/', 'fal-ai/kling-image/v4/'],
  ['microsoft/mai-image-2.7/flash/text-to-image', 'fal-ai/mai-image-2.7/flash'],
  ['microsoft/mai-image-2.7/text-to-image', 'fal-ai/mai-image-2.7'],
  ['microsoft/', 'fal-ai/'],
  ['minimax/h3-image/highspeed/text-to-image', 'fal-ai/minimax-h3-image-cpu/highspeed'],
  ['minimax/h3-image/text-to-image', 'fal-ai/minimax-h3-image-cpu'],
  ['minimax/h3-image/', 'fal-ai/minimax-h3-image-cpu/'],
  ['krea/v3/edit', 'fal-ai/krea-3-cpu'],
  ['krea/v3/', 'fal-ai/krea-3-cpu/'],
  ['krea/v2/medium/turbo/', 'fal-ai/krea/v2/medium-turbo/'],
  ['luma/agent/', 'fal-ai/luma-agent/'],
  ['fal-ai/hunyuan-image/v3/instruct/text-to-image', 'fal-ai/hunyuan-image-3-instruct-gpu'],
  ['fal-ai/hunyuan-image/v3/instruct/', 'fal-ai/hunyuan-image-3-instruct-gpu/'],
  ['fal-ai/hidream-o1-image/dev', 'fal-ai/hidream-o1-image-dev'],
  ['ideogram/vector/', 'fal-ai/ideogram-vector/'],
  ['fal-ai/z-image/base', 'fal-ai/z-image-base/base'],
  ['pixelcut/', 'Pixelcut/'],
  ...['bytedance/', 'ideogram/', 'krea/', 'topaz/'].map((maker) => [maker, `fal-ai/${maker}`]),
];
const imageSpec = (id) => {
  const [from, to] = IMAGE_SPECS.find(([prefix]) => id.startsWith(prefix)) ?? ['', ''];
  return to + id.slice(from.length);
};
const SPEC_ALIAS = {
  // First, so an id spelled out below keeps its own.
  ...Object.fromEntries(Object.values(IMAGE).flat().map((id) => [id, imageSpec(id)])),
  ...Object.fromEntries(Object.values(VIDEO).flat().map((id) => [id, videoSpec(id)])),
  'fal-ai/flux-2': 'fal-ai/flux-2-dev',
  // Seen 2026-11-04: the rest of FLUX.2 on fal; input schemas identical to the
  // queue specs the adapter cites.
  'fal-ai/flux-2/edit': 'fal-ai/flux-2-dev/edit',
  'fal-ai/flux-2/turbo/edit': 'fal-ai/flux-2-turbo-flash/turbo/edit',
  'fal-ai/flux-2/flash': 'fal-ai/flux-2-turbo-flash/flash',
  'fal-ai/flux-2/flash/edit': 'fal-ai/flux-2-turbo-flash/flash/edit',
  'fal-ai/flux-2/klein/4b': 'fal-ai/flux-2-klein/4b',
  'fal-ai/flux-2/klein/4b/edit': 'fal-ai/flux-2-klein/4b/edit',
  'fal-ai/flux-2/klein/9b': 'fal-ai/flux-2-klein/9b',
  'fal-ai/flux-2/klein/9b/edit': 'fal-ai/flux-2-klein/9b/edit',
  'fal-ai/flux-2/klein/4b/base': 'fal-ai/flux-2-klein/4b/base',
  'fal-ai/flux-2/klein/4b/base/edit': 'fal-ai/flux-2-klein/4b/base/edit',
  'fal-ai/flux-2/klein/9b/base': 'fal-ai/flux-2-klein/9b/base',
  'fal-ai/flux-2/klein/9b/base/edit': 'fal-ai/flux-2-klein/9b/base/edit',
  // Seen 2026-10-30: the queue specs fal.ai serves per endpoint use the ids
  // themselves; the Platform API's are written for these paths.
  'fal-ai/hunyuan-3d/v3.1/pro/image-to-3d': 'fal-ai/hunyuan-3d-pro-image-to-3d/v3.1/pro/image-to-3d',
  'tripo3d/h3.1/multiview-to-3d': 'fal-ai/tripo3d/h3.1/multiview-to-3d',
  // Seen 2026-11-04: FLUX 3's Platform API specs are written for fal-ai/
  // paths. Their input schemas match the per-endpoint queue specs the adapter
  // cites field for field.
  'blackforestlabs/flux-3/text-to-image': 'fal-ai/flux-3-image',
  'blackforestlabs/flux-3/edit-image': 'fal-ai/flux-3-image/edit',
  'blackforestlabs/flux-3/klein/text-to-image': 'fal-ai/flux-3-image-klein-cpu/text-to-image',
  'blackforestlabs/flux-3/klein/edit-image': 'fal-ai/flux-3-image-klein-cpu/edit-image',
  'blackforestlabs/flux-3/klein/base/text-to-image/lora': 'fal-ai/flux-3-image-klein-cpu/base/text-to-image/lora',
  'blackforestlabs/flux-3/klein/base/edit-image/lora': 'fal-ai/flux-3-image-klein-cpu/base/edit-image/lora',
  // FLUX 3 video and FLUX 3 Max ("alligator"), seen 2026-11-04; input schemas
  // identical to the queue specs the adapter cites.
  'blackforestlabs/flux-3/text-to-video': 'fal-ai/flux-3/text-to-video',
  'blackforestlabs/flux-3/text-to-video/draft': 'fal-ai/flux-3/text-to-video/draft',
  'blackforestlabs/flux-3/image-to-video': 'fal-ai/flux-3/image-to-video',
  'blackforestlabs/flux-3/image-to-video/draft': 'fal-ai/flux-3/image-to-video/draft',
  'blackforestlabs/flux-3/first-last-frame-to-video': 'fal-ai/flux-3/first-last-frame-to-video',
  'blackforestlabs/flux-3/first-last-frame-to-video/draft': 'fal-ai/flux-3/first-last-frame-to-video/draft',
  'blackforestlabs/flux-3/keyframes-to-video': 'fal-ai/flux-3/keyframes-to-video',
  'blackforestlabs/flux-3/keyframes-to-video/draft': 'fal-ai/flux-3/keyframes-to-video/draft',
  'blackforestlabs/flux-3-max/text-to-video': 'fal-ai/alligator/text-to-video',
  'blackforestlabs/flux-3-max/image-to-video': 'fal-ai/alligator/image-to-video',
  'blackforestlabs/flux-3-max/keyframes-to-video': 'fal-ai/alligator/keyframes-to-video',
  // Seen 2026-11-04: Recraft V4.1 Flash's Platform API spec sits under fal-ai/.
  'recraft/v4.1/flash/text-to-image': 'fal-ai/recraft/v4.1/flash/text-to-image',
  'recraft/v4/style/text-to-image': 'fal-ai/recraft/v4/style/text-to-image',
  'recraft/v4/style/pro/text-to-image': 'fal-ai/recraft/v4/style/pro/text-to-image',
  'recraft/v4/style/text-to-vector': 'fal-ai/recraft/v4/style/text-to-vector',
  'recraft/v4/style/pro/text-to-vector': 'fal-ai/recraft/v4/style/pro/text-to-vector',
  // Seen 2026-12-23: input schemas identical to the queue specs the adapters cite.
  'recraft/v4.1/flash/v2/text-to-image': 'fal-ai/recraft/v4.1/flash/v2/text-to-image',
  'recraft/vectorize/pro': 'fal-ai/recraft/vectorize/pro',
  'recraft/remove-background': 'fal-ai/recraft/remove-background',
  'blackforestlabs/flux-3.1/text-to-image': 'fal-ai/flux-3.1-image',
  'blackforestlabs/flux-3.1/edit-image': 'fal-ai/flux-3.1-image/edit',
  'blackforestlabs/flux-3.1/fast/text-to-image': 'fal-ai/flux-3.1-image/fast',
  'blackforestlabs/flux-3.1/fast/edit-image': 'fal-ai/flux-3.1-image/fast/edit',
  'blackforestlabs/flux-3.1/text-to-video': 'fal-ai/flux-3.1-video/text-to-video',
  'blackforestlabs/flux-3.1/image-to-video': 'fal-ai/flux-3.1-video/image-to-video',
  'blackforestlabs/flux-3.1/reference-to-video': 'fal-ai/flux-3.1-video/reference-to-video',
  'blackforestlabs/flux-3.1/fast/text-to-video': 'fal-ai/flux-3.1-video/fast/text-to-video',
  'blackforestlabs/flux-3.1/fast/image-to-video': 'fal-ai/flux-3.1-video/fast/image-to-video',
  'blackforestlabs/flux-3.1/fast/reference-to-video': 'fal-ai/flux-3.1-video/fast/reference-to-video',
  'blackforestlabs/flux-3/extend-video': 'fal-ai/flux-3/extend-video',
  'blackforestlabs/flux-3/extend-video/draft': 'fal-ai/flux-3/extend-video/draft',
  // The edits and extensions of a clip.
  'blackforestlabs/flux-3/edit-video': 'fal-ai/flux-3/edit-video',
  'kling/v4/video-to-video/edit': 'fal-ai/kling-video/v4/video-to-video/edit',
  'kling/v4/flash/video-to-video': 'fal-ai/kling-video/v4/flash/video-to-video/edit',
  'google/gemini-omni-flash/v1.1/edit': 'fal-ai/gemini-omni-1.1-flash/edit',
  'google/gemini-omni-flash/v1.2/edit': 'fal-ai/gemini-omni-1.2-flash/edit',
  'alibaba/happy-wan/edit-video': 'fal-ai/happy-wan/edit-video',
  'alibaba/happy-wan/extend-video': 'fal-ai/happy-wan/extend-video',
  'alibaba/happy-wan/prime/edit-video': 'fal-ai/happy-wan/prime/edit-video',
  'alibaba/happy-wan/prime/extend-video': 'fal-ai/happy-wan/prime/extend-video',
  'alibaba/happy-horse/video-edit': 'fal-ai/happy-horse/video-edit',
  'xai/grok-imagine-video/edit-video': 'fal-ai/xai/edit-video',
  'xai/grok-imagine-video/extend-video': 'fal-ai/xai/extend-video',
  'meta/muse-video-2/continue-video': 'fal-ai/marble-dune/continue-video',
  'meta/muse-video-2/video-to-video': 'fal-ai/marble-dune/video-to-video',
  'luma/agent/ray/v3.2/reframe': 'fal-ai/luma-agent/ray/v3.2/reframe',
  'bria/video/erase/prompt': 'bria/bria_video_eraser/erase/prompt',
  'bria/genfill/v2': 'bria/fibo-edit/genfill',
  'bria/fibo-edit-1.5/eraser': 'bria/fibo-edit-1.5-eraser/eraser',
  'bria/upscale/image/exact': 'bria/fibo-2-upscaler',
  'bria/extract-object': 'bria/object-extraction/extract-object',
  'lightricks/ltx-2.5/text-to-video/pro': 'fal-ai/ltx-2.5/text-to-video/pro',
  'lightricks/ltx-2.5/image-to-video/pro': 'fal-ai/ltx-2.5/image-to-video/pro',
  'lightricks/ltx-2.5/text-to-video/fast': 'fal-ai/ltx-2.5/text-to-video/fast',
  'lightricks/ltx-2.5/image-to-video/fast': 'fal-ai/ltx-2.5/image-to-video/fast',
  // Seen 2026-12-23: the 3D partners' specs, most of them the same path under fal-ai/. Their
  // input schemas are identical to the queue specs the adapter cites.
  'hunyuan-3d/v3.6/text-to-3d': 'fal-ai/hunyuan-3d-v36/v3.6/text-to-3d',
  'hunyuan-3d/v3.6/image-to-3d': 'fal-ai/hunyuan-3d-v36/v3.6/image-to-3d',
  'bytedance/seed3d/v3': 'fal-ai/myth3d',
  'bytedance/seed3d/v3/texture': 'fal-ai/myth3d/texture',
  'hitem3d/hi3d/v3.0/image-to-3d': 'fal-ai/hitem3d/v3.0/image-to-3d',
  'hitem3d/hi3d/v3.0/multi-view-to-3d': 'fal-ai/hitem3d/v3.0/multi-view-to-3d',
  'hitem3d/hi3d/split': 'fal-ai/hitem3d/split',
  'speridlabs/idol/max': 'fal-ai/idol/max',
  'speridlabs/idol/max/turbo': 'fal-ai/idol/max/turbo',
  ...Object.fromEntries([
    'meshy/v7.5/text-to-3d', 'meshy/v7.5/image-to-3d', 'meshy/v7.5/multi-image-to-3d',
    'meshy/v7.1/text-to-3d', 'meshy/v7.1/image-to-3d', 'meshy/v7.1/multi-image-to-3d',
    'meshy/t3-preview/text-to-3d', 'meshy/t3-preview/image-to-3d',
    'meshy/t2.5/text-to-3d', 'meshy/t2.5/image-to-3d', 'meshy/t2/text-to-3d', 'meshy/t2/image-to-3d',
    'meshy/v7/retexture', 'meshy/n1/retexture', 'meshy/v6-lite/retexture',
    'tripo3d/h3.5/text-to-3d', 'tripo3d/h3.5/image-to-3d', 'tripo3d/h3.5/multiview-to-3d',
    'tripo3d/p2/text-to-3d', 'tripo3d/p2/image-to-3d', 'tripo3d/h3.1/text-to-3d', 'tripo3d/h3.1/image-to-3d',
    'tripo3d/p1/image-to-3d',
    'hyper3d/lowpoly/text-to-3d', 'hyper3d/lowpoly/image-to-3d', 'hyper3d/lowpoly/mesh-to-3d', 'hyper3d/rigging',
  ].map((id) => [id, `fal-ai/${id}`])),
};

const findUrl = (ids) => `${API}?${ids.map((id) => `endpoint_id=${encodeURIComponent(id)}`).join('&')}&expand=openapi-3.0`;
// fal's "unknown endpoint" answer: {"error":{"type":"not_found","message":"Endpoint(s) not found"}}.
const unknownEndpoint = (res) => res.status === 404 && /"type"\s*:\s*"not_found"/.test(res.body ?? '');

/**
 * Find mode for one chunk of carried ids. Since 2026-11 fal answers 404
 * "Endpoint(s) not found" for the whole call once a single id has left its
 * registry (seen 2026-11-16 for fal-ai/aura-flow and
 * fal-ai/stable-diffusion-v35-medium), which used to come back as an entry
 * without metadata. Then the chunk is asked again id by id: an id fal does not
 * know comes back as `{ endpoint_id, metadata: null }` ("not in the model
 * registry": absent, so `missing upstream`, or `(typings)` while a catalog page
 * still lists it), and the others keep their schemas. Any other answer passes
 * through as it is, so a moved API still fails the source.
 */
async function findChunk(ids, url, get) {
  const res = await get(url);
  if (!unknownEndpoint(res)) return res;
  const models = [];
  for (const id of ids) {
    const one = await get(findUrl([id]));
    if (unknownEndpoint(one)) {
      models.push({ endpoint_id: id, metadata: null });
      continue;
    }
    if (one.error || one.status >= 400) return one;
    const parsed = JSON.parse(one.body);
    if (!Array.isArray(parsed.models)) throw new Error(`${id}: response has no \`models\` array`);
    models.push(...parsed.models);
  }
  return { status: 200, contentType: 'application/json', body: JSON.stringify({ models }) };
}

// Registry status and input schema of each carried endpoint, sorted by id.
function carriedSnapshot(res, ours) {
  return [...res.models]
    .sort((a, b) => a.endpoint_id.localeCompare(b.endpoint_id))
    .map((m) => {
      const status = m.metadata ? `${m.metadata.status} ${m.metadata.category}` : 'not in the model registry';
      // Only when fal sets them (null today), so an announced shutdown changes this line.
      const lifecycle = [['retires_at', m.retires_at], ['replacement', m.replacement]]
        .filter(([, v]) => v !== null && v !== undefined)
        .map(([k, v]) => ` · ${k} ${typeof v === 'string' ? v : JSON.stringify(v)}`)
        .join('');
      const specId = SPEC_ALIAS[m.endpoint_id] ?? m.endpoint_id;
      const schema = m.openapi ? openapiExcerpt(m.openapi, { paths: [`/${specId}`], ours }) : '(no openapi)\n';
      const alias = specId === m.endpoint_id ? '' : ` (spec written for ${specId})`;
      return `## ${m.endpoint_id} — ${status}${lifecycle}${alias}\n${schema}`;
    })
    .join('\n');
}

export default {
  provider: 'fal',
  models: MODELS,
  unpublishedPrices: {
    'fal/sdxl': "billed by compute time only (2026-12-23): the row's price is litegen's estimate",
  },
  sources: [
    {
      key: 'catalog-1',
      url: `${API}?limit=1000`,
      expect: 'json',
      extract: (page) => catalogIds(page, { last: false }),
      snapshot: () => CATALOG_NOTE,
      // A fixed note, not a schema: the carried-* snapshots are the typings.
      typings: false,
    },
    {
      key: 'catalog-2',
      url: `${API}?limit=1000&cursor=Mg==`,
      expect: 'json',
      extract: (page) => catalogIds(page, { last: true }),
      snapshot: () => CATALOG_NOTE,
      typings: false,
    },
    // find mode, in chunks: fal's Platform API answers at most 10 endpoint_id
    // params per call and silently drops the rest (12 requested returned 10 on
    // 2026-09-11), which would quietly shrink this source's schema coverage as
    // models are added. One source per chunk keeps every carried endpoint's
    // input schema snapshotted; a dropped endpoint then shows up as its section
    // disappearing from the snapshot diff.
    ...carriedChunks.map(({ key, ids }) => ({
      key,
      url: findUrl(ids),
      fetch: (url, get) => findChunk(ids, url, get),
      expect: 'json',
      extract: (res) => {
        if (!Array.isArray(res.models)) throw new Error('response has no `models` array');
        return res.models.filter((m) => m.metadata?.status === 'active').map((m) => m.endpoint_id);
      },
      // Still served (fal-ai/aura-flow from 2026-10-27 until it left the registry): not active, not gone.
      deprecated: (res) => res.models.filter((m) => m.metadata?.status === 'deprecated').map((m) => m.endpoint_id),
      // Asked by id and unknown to the registry: gone, even while a catalog
      // page still lists it (fal-ai/stable-diffusion-v35-medium, 2026-11-16).
      gone: (res) => res.models.filter((m) => !m.metadata).map((m) => m.endpoint_id),
      snapshot: (res, _body, { ours }) => carriedSnapshot(res, ours),
    })),
  ],
  acknowledged: [
    { pattern: /\/stream$/, reason: 'streaming transport of the parent endpoint (same model and input schema), not a separate model' },
    // fal audit F32 (2026-10-30): matches the FLUX family name only.
    { pattern: /^fal-ai\/flux-3-action\/so101$/, reason: 'not a media model: a robot-arm action policy (SO-101) whose id happens to match the FLUX family name' },
    // Seen 2026-11-04: the klein *base* /lora endpoints are a different model
    // (undistilled), carried as fal/flux-3-image-klein-base, so this pattern
    // leaves them out.
    {
      pattern: /^blackforestlabs\/flux-3\/klein\/(?:text-to-image|edit-image)\/lora$/,
      reason: 'the LoRA twins of fal/flux-3-image-klein: the same distilled model plus optional custom LoRAs ("loras … maximum 3"), and litegen takes no LoRA input anywhere (2026-11-04)',
    },
    // Skips decided 2026-09-11 (docs/superpowers/2026-09-11-model-drift-decisions.md).
    {
      pattern: /^fal-ai\/ltx-video-13b-distilled(?:\/image-to-video)?$/,
      reason: 'skipped 2026-09-11: superseded by fal/ltx-2.3; fal/video is kept for existing callers',
    },
    {
      // FLUX 3's generation endpoints are carried since 2026-11-04 (fal/flux-3-video,
      // -video-draft, -max-video), extend-video, its draft and edit-video since
      // 2026-12-23.
      id: 'blackforestlabs/flux-3/draft-enhance',
      reason: "re-renders a FLUX 3 draft from the draft's draft_cache file, which litegen's video output does not keep (2026-11-04)",
    },
    {
      id: 'blackforestlabs/flux-video-upscale',
      reason: "skipped 2026-09-11: a FLUX video tool, skipped with BFL's own flux-tools/*",
    },
    // FLUX.2 [pro] (and its outpaint), [max], [flex], [klein] and dev's turbo,
    // flash and edit are carried since 2026-11-04.
    {
      pattern: /^fal-ai\/flux-2\/lora(?:\/|$)|^fal-ai\/flux-2-lora-gallery\/|^fal-ai\/flux-2\/klein\/(?:4b|9b)(?:\/base)?(?:\/edit)?\/lora$/,
      reason: 'FLUX.2 LoRA endpoints (dev, the LoRA gallery, klein): custom LoRA weights, and litegen takes no LoRA input anywhere (2026-11-04)',
    },
    {
      id: 'fal-ai/flux-2/klein/realtime',
      reason: 'a realtime endpoint priced per compute second ("$0.00194 per compute seconds") with no queue or sync request to send (2026-11-04)',
    },
    {
      pattern:
        /^fal-ai\/flux-1\/|^fal-ai\/flux\/(?:dev|schnell)\/|^fal-ai\/flux\/(?:krea|srpo)(?:\/|$)|^fal-ai\/flux-(?:general|kontext|kontext-lora|krea-lora|lora|lora-canny|lora-depth|lora-fill)(?:\/|$)|^fal-ai\/flux-control-lora-(?:canny|depth)(?:\/|$)|^rundiffusion-fal\/(?:juggernaut-flux|rundiffusion-photo-flux)/,
      reason: 'skipped 2026-09-11: FLUX.1 re-hosts, LoRA, control and community variants',
    },
    ...['fal-ai/flux-pulid', 'fal-ai/flux-subject', 'fal-ai/flux-vision-upscaler'].map((id) => ({
      id,
      reason: 'skipped 2026-09-11: FLUX.1 re-hosts, LoRA, control and community variants',
    })),
    // FLUX.1 [pro] Kontext, ultra, Redux, fill and erase are carried since
    // 2026-11-04, and its try-on since 2026-12-23. These stay out:
    {
      pattern: /^fal-ai\/flux-pro\/(?:v1\.1-ultra-finetuned|v1\/fill-finetuned)$/,
      reason: "BFL fine-tunes (a finetune_id and finetune_strength): litegen takes no fine-tuned weights (2026-11-04)",
    },
    {
      pattern:
        /^fal-ai\/(?:fast-fooocus-sdxl|fast-lightning-sdxl|fast-sdxl-controlnet-canny|sdxl-controlnet-union)(?:\/|$)|^fal-ai\/fast-sdxl\/|^fal-ai\/stable-diffusion-v(?:15|3-medium|35-large)(?:\/|$)/,
      reason: 'skipped 2026-09-11: SDXL and SD 1.5/3/3.5 variants',
    },
    // Recraft V3 with its image-to-image twin, V4, V4.1, the V4 style endpoints,
    // vectorize and upscale are carried since 2026-11-04.
    {
      id: 'fal-ai/recraft-20b',
      reason: 'Recraft V2, carried as fal/recraft-v2 until 2026-12-23: fal stops serving it on 2026-12-31 and names Recraft V4.1 its successor',
    },
    {
      pattern: /^(?:recraft\/v4(?:\/pro)?|fal-ai\/recraft\/v3)\/create-style$/,
      reason: 'answers a style_id, not an image: the id goes to the carried style rows as extra.style_id (2026-11-04)',
    },
    {
      pattern:
        /^fal-ai\/ltx-2-19b\/|^fal-ai\/ltx-2\.3-22b\/|^fal-ai\/ltx-2\.3-quality\/(?!(?:text|image)-to-video$)|^fal-ai\/ltx-2\.3\/(?:audio-to-video|extend-video|reframe|(?:text|image)-to-video\/fast)$|^fal-ai\/ltx-video-13b-distilled\/(?:extend|multiconditioning)$|^fal-ai\/ltx-video-v095(?:\/|$)|^fal-ai\/ltxv-13b-098-distilled(?:\/|$)|^lightricks\/ltx-2\.5\/(?!(?:text|image)-to-video\/(?:pro|fast)$)/,
      reason: 'skipped 2026-09-11: the other LTX endpoints (fal/ltx-2.3 carries the LTX-2.3 Pro text/image-to-video pair; LTX-2.5 Pro and Fast and LTX-2.3 Quality text/image-to-video are carried since 2026-12-23, and LTX-2.3 retake-video since 2026-12-27)',
    },
    // ─── The resold image models' other endpoints, read 2026-12-23 ──────────────────────────────
    {
      pattern: /^(?:krea\/v3|ideogram\/v4|fal-ai\/(?:krea-2|ernie-image|z-image|qwen-image))[-/](?:.*[/-])?lora(?:-gallery)?(?:\/|$)|^fal-ai\/qwen-image-edit-2511-multiple-angles$/,
      reason: 'custom LoRA weights and the LoRA galleries of carried or replaced models: litegen takes no LoRA input anywhere (2026-12-23)',
    },
    {
      pattern: /\/(?:layerize(?:-text)?|layer-decomposition|svg-layering)$|^fal-ai\/qwen-image-layered$/,
      reason: 'layer decomposition: one image in, a set of layers out, and litegen returns one image a request (2026-12-23)',
    },
    {
      pattern: /^bytedance\/seedream\/v5\/pro\/us\/(?:text-to-image|edit)$/,
      reason: "fal/seedream-5-pro run in the US, at the same price ($0.0675 up to 1536 × 1536 pixels, $0.135 above, $0.0045 for each input image after the first; 2026-12-23)",
    },
    {
      pattern: /^fal-ai\/gemini-(?:3-pro|3\.1-flash)-image-preview(?:\/edit)?$/,
      reason: 'aliases of fal-ai/nano-banana-pro and fal-ai/nano-banana-2, at the same prices, which the rows of those names call (2026-12-23)',
    },
    {
      id: 'google/nano-banana-3/dense-perception',
      reason: 'answers a depth map, surface normals or a flat-color map of every instance, none of which litegen has a task for (2026-12-23)',
    },
    {
      pattern: /^topaz\/(?:sharpen|denoise|restore|adjust)\/image$/,
      reason: "Topaz's filters keep the image's size: litegen has no such task, and they are billed by it (2026-12-23)",
    },
    { id: 'pixelcut/product-photo', reason: 'places a cutout on a plain or given canvas with margins, a shadow and a watermark: compositing, not a task litegen has (2026-12-23)' },
    {
      pattern: /^fal-ai\/z-image\/turbo\/(?:controlnet|tiling)$/,
      reason: 'a control image (canny, depth, pose) and seamless tiling: litegen has no input for either (2026-12-23)',
    },
    {
      pattern:
        /^meta\/muse-image\/|^xai\/grok-imagine-image(?:\/edit)?$|^fal-ai\/(?:nano-banana|gemini-25-flash-image)(?:\/edit)?$|^fal-ai\/bytedance\/seedream\/v4\/|^ideogram\/v4(?:\/(?:fast|instant|image-to-image|tiling))?$|^fal-ai\/ideogram\/(?:v2a?|v3|character)(?:\/|$)(?!replace-background$)|^fal-ai\/ideogram\/upscale$|^fal-ai\/kling-image\/o1$|^fal-ai\/hunyuan-image\/v(?:2\.1|3)\/text-to-image$|^fal-ai\/vidu\/reference-to-image$|^fal-ai\/qwen-image(?:-edit(?:-plus|-2509)?)?(?:\/(?:image-to-image|inpaint))?$|^fal-ai\/hidream-i1-(?:full|fast)(?:\/image-to-image)?$|^fal-ai\/minimax\/image-01(?:\/subject-reference)?$/,
      reason:
        'generations their makers have replaced (2026-12-23): Muse Image 1, Grok Imagine Image 1, Nano Banana 1, Seedream 4.0, Ideogram 2.0 to 4.0 and its first upscaler, Kling Image O1, HunyuanImage 2.1 and the base model of 3.0, Vidu Q1, Qwen-Image and Edit up to 2509, HiDream-I1, MiniMax image-01',
    },
    { id: 'baidu/unlimited-svg', reason: 'traces an image into SVG at $0.10 per 1,000 tokens written, so the price is known only afterwards ($3.07 at its 30,720 most; 2026-12-23)' },
    // ─── The resold video models' other endpoints, read 2026-12-23 ──────────────────────────────
    {
      pattern: /^bytedance\/seedance-2\.[05]\/us\/(?:text|image|reference)-to-video$|^alibaba\/happy-wan\/us\//,
      reason: "the same models run in the US (2026-12-23): Seedance 2.5 at the carried rows' price, Seedance 2.0 at it but $0.7484/s at 1080p (10% more), HappyWan Prime at it but without 4K",
    },
    {
      pattern: /^bytedance\/seedance-2\.5\/us\/draft\/complete$|^kling\/v4\.5-preview\/draft-to-video$/,
      reason: "renders a draft again from the draft_id its own first run answered, which litegen doesn't keep (2026-12-23)",
    },
    { id: 'google/gemini-omni-flash/v1.2/upscale', reason: 'enlarges a clip, which litegen has no task for (2026-12-23)' },
    {
      pattern: /^minimax\/h3-max\/(?:3d-to-video|recast|reframe-video|relight)$/,
      reason:
        "3D scenes, recasting and relighting take inputs litegen has none for (a scene file, a cast, a rendered light sphere), and reframe-video also bills the seconds its windows overlap, of a length fal doesn't give (2026-12-23)",
    },
    {
      pattern: /^fal-ai\/kling-video\/o3\/(?:standard|pro|4k)\/video-to-video\/reference$|^fal-ai\/kling-video\/v(?:2\.6|3)\/(?:standard|pro)\/motion-control$/,
      reason: 'a new shot guided by a reference video: litegen has no input for one, and no task it fits (2026-12-23)',
    },
    {
      id: 'google/gemini-omni-flash/v1.2/reference-to-video',
      reason: 'bills "text and thought output tokens" at no published rate, so it can\'t be quoted; fal/gemini-omni-flash-1.1 carries references (2026-12-23)',
    },
    {
      id: 'minimax/h3-max/extend-video',
      reason: "adds reference tokens over 4,096 to the seconds it makes, and fal doesn't say how many the source's ending counts as; fal/minimax-h3-max-turbo-extend-video bills none (2026-12-23)",
    },
    {
      pattern: /^minimax\/h3-max\/(?:camera-controls|insert-video|lip-sync\/image-to-video)$|^minimax\/h3\/(?:text|image|reference)-to-video\/lora$/,
      reason: 'a camera path, a scene spliced into a clip, a driving audio track and custom LoRA weights: litegen has no input for any of them (2026-12-23)',
    },
    {
      pattern: /^fal-ai\/kling-video\/(?:ai-avatar\/|lipsync\/|v1\/(?:standard|pro)\/ai-avatar$|v1(?:\.\d)?\/(?:standard|pro)\/effects$)/,
      reason: 'talking avatars and lip-sync, which need an audio track, and the effect templates of Kling 1.x (2026-12-23)',
    },
    {
      pattern: /^fal-ai\/kling-video\/(?:o1|v2\.5-turbo|v2\.6)\/(?!.*\/motion-control$)/,
      reason: 'older Kling generations: Kling 3.0, O3, 4.0 and 4.5 are carried (2026-12-23)',
    },
    { pattern: /^fal-ai\/veo3(?:\/|$)/, reason: 'Veo 3, the generation before the carried Veo 3.1 (2026-12-23)' },
    {
      pattern: /^google\/gemini-omni-flash(?:\/(?:edit|image-to-video|reference-to-video))?$/,
      reason: 'the first Gemini Omni Flash, billed by "total token consumption"; 1.1 and 1.2 are carried (2026-12-23)',
    },
    { pattern: /^alibaba\/happy-horse\/(?:text|image|reference)-to-video$/, reason: 'Happy Horse 1.0: the carried 1.1 costs the same at 720p and less at 1080p (2026-12-23)' },
    {
      pattern: /^wan\/v2\.6\/|^fal-ai\/wan-25-preview\//,
      reason: 'Wan 2.6 and 2.5: Wan 2.7, 3.0 and HappyWan are carried (2026-12-23)',
    },
    {
      pattern: /^fal-ai\/(?:krea-wan-14b|wan-22-vace-fun-a14b|wan-i2v|wan-i2v-lora|wan-pro|wan-t2v-lora|wan-vace-14b|wan-vace-apps)(?:\/|$)|^fal-ai\/wan\/v2\.2-/,
      reason: "Wan 2.1 and 2.2, which fal retires on 2027-01-04 in favour of MiniMax H3 Max and Max Turbo (the registry's retires_at and replacement, 2026-12-23), both carried",
    },
    { pattern: /^fal-ai\/minimax\/(?:hailuo-02(?:-fast)?|video-01(?:-[a-z-]+)?)(?:\/|$)/, reason: 'Hailuo 02 and the 01 series: Hailuo 2.3 and H3 are carried (2026-12-23)' },
    {
      pattern: /^fal-ai\/pixverse\/(?:v3\.5|v4|v4\.5|v5|v5\.5|v5\.6)\/|^fal-ai\/pixverse\/(?:extend(?:\/fast)?|lipsync|sound-effects|swap)$/,
      reason: 'PixVerse 3.5 to 5.6 and the tools of those versions: V6, V6 Max, C1 and V7 are carried (2026-12-23)',
    },
    {
      pattern: /^fal-ai\/vidu\/(?:q1|q2)\/(?:text|image|reference|start-end)-to-video(?:\/(?:pro|turbo))?$|^fal-ai\/vidu\/(?:image|reference|start-end|template)-to-video$/,
      reason: 'Vidu 1.5, 2.0, Q1 and Q2: Q3 and Q4 are carried, and Q2\'s extension, the one Vidu has here (2026-12-23)',
    },
    { pattern: /^tbc\/(?:mischief\/)?mischief-1\/image-to-video$/, reason: "TBC's first Mischief, listed at two paths: Mischief 2 is carried (2026-12-23)" },
    { id: 'kandinsky/video-sr/v2', reason: 'upscales a clip: litegen has no video upscaling task, and the price follows the source (2026-12-23)' },
    // Structural noise in the SAM and Bria families, acknowledged 2026-12-23.
    {
      pattern: /^fal-ai\/sam-3(?:-1)?\/(?:image|video)-rle$/,
      reason: 'format twin (2026-12-23): the same model as …/image or …/video, answering run-length encoded masks instead of images',
    },
    {
      id: 'fal-ai/sam-3/image/embed',
      reason: 'answers an image embedding (embedding_b64), not an image or a mask (2026-12-23)',
    },
    {
      pattern: /^bria\/(?:fibo(?:-lite)?\/generate\/structured_prompt|fibo-edit\/edit\/structured_instruction)$/,
      reason: "answers the JSON document behind a FIBO prompt (text-to-json), not an image (2026-12-23)",
    },
    {
      id: 'bria/ad-delayer',
      reason: 'answers a JSON layer document of an ad (image-to-json), not an image (2026-12-23)',
    },
    {
      id: 'bria/video/background-removal/realtime',
      reason: 'realtime transport of bria/video/background-removal/v3 (the same VRMBG 3.0 model over a live connection), not a queue or sync request (2026-12-23)',
    },
    {
      pattern: /^bria\/bria_video_eraser\/erase\/(?:keypoints|mask|prompt)$/,
      reason: 'the earlier path of bria/video/erase/{keypoints,mask,prompt}: the same model, input and price (2026-12-23)',
    },
    // The 3D families' superseded endpoints, each with the shutdown its vendor announced (2026-12-23).
    {
      pattern: /^meshy\/v7\/(?:text|image|multi-image)-to-3d$/,
      reason: 'Meshy retires meshy-7 geometry on 2026-12-31 (docs.meshy.ai/api/deprecations); its replacement meshy-7.1 is carried (fal/meshy-v7.1), and so is meshy-7 as a texture model (fal/meshy-v7-retexture)',
    },
    {
      pattern: /^fal-ai\/meshy\/v6\/(?:text|image)-to-3d$|^meshy\/v6\/retexture$/,
      reason: 'Meshy retires meshy-6 on 2027-01-28 for 3D models and textures (docs.meshy.ai/api/deprecations); fal/meshy-v7.5 and fal/meshy-v7-retexture are carried',
    },
    {
      pattern: /^fal-ai\/hunyuan-3d\/v3\.1\/(?:pro\/text-to-3d|rapid\/(?:text|image)-to-3d)$/,
      reason: "fal retires them on 2027-02-08 in favour of hunyuan-3d/v3.6 (the registry's retires_at and replacement), carried as fal/hunyuan3d-v3.6",
    },
    {
      pattern: /^tripo3d\/tripo\/v2\.5\/(?:image|multiview)-to-3d$/,
      reason: 'Tripo retired v2.5-20250123 on 2026-12-01 ("returns HTTP 400 (`code=2015`)", developers.tripo3d.ai); fal/tripo-h3.5 and fal/tripo-h3.1 are carried',
    },
    {
      id: 'meshy/rigging',
      reason: 'the same input schema and price as fal-ai/meshy/rigging, which fal/meshy-rig calls (compared 2026-12-23)',
    },
  ],
};
