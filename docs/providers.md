# Vendors and their models

Every model LiteGen's catalog has, vendor by vendor. A request names one by its id,
`<vendor>/<model>`: the first part says who makes it. Several vendors resell the models of
others, so one model can be there under two or three ids, at each one's price.

The tables on this page are written from the catalog (`models/*.yaml`) by
`node scripts/docs/providers.mjs`. A running server knows more: `GET /v1/models` says which of them
your key can use now, and `GET /v1/models/{id}` every setting a model takes
([the API](api.md#models)). The dashboard's Models page shows the same, with your markup in the
prices if you have set one.

**The price** is what a plain request costs, in US dollars: one with the model's own size, quality and
length, which stands beside it for a clip. What yours costs, ask for:
[quotes](api.md#what-it-costs). A row that says `until` a date is a model its vendor
shuts down then.

**Setting a vendor up** takes its key, as a variable in `.env`, in the config file or on the dashboard:
[provider-config.md](provider-config.md). A model that isn't here can be added while LiteGen runs, under
Gateway → Models or with `POST /v1/admin/models` ([how](management-api.md#gateway-admin)), and
[another vendor's name for one](provider-config.md#model_mapping) given in the settings.

<!-- overview -->

| Vendor | Its key | Pictures | Video | 3D |
| --- | --- | --- | --- | --- |
| [OpenAI](#openai) | `OPENAI_API_KEY` | 5 |  |  |
| [Google](#google) | `GOOGLE_API_KEY` | 7 |  |  |
| [Black Forest Labs](#black-forest-labs) | `BFL_API_KEY` | 14 | 4 |  |
| [Ideogram](#ideogram) | `IDEOGRAM_API_KEY` | 24 | 5 |  |
| [Recraft](#recraft) | `RECRAFT_API_TOKEN` | 33 |  |  |
| [Leonardo.Ai](#leonardoai) | `LEONARDO_API_KEY` | 1 | 4 |  |
| [Runway](#runway) | `RUNWAY_API_KEY` | 29 | 34 | 4 |
| [Luma](#luma) | `LUMA_API_KEY` | 2 | 3 |  |
| [Kling](#kling) | `KLING_API_KEY` | 5 | 9 |  |
| [MiniMax](#minimax) | `MINIMAX_API_KEY` | 4 | 16 |  |
| [ByteDance](#bytedance) | `ARK_API_KEY` or `BYTEDANCE_API_KEY` | 6 | 9 |  |
| [xAI](#xai) | `XAI_API_KEY` or `GROK_API_KEY` | 2 | 5 |  |
| [Alibaba Cloud](#alibaba-cloud) | `DASHSCOPE_API_KEY` | 10 | 14 |  |
| [Amazon Bedrock](#amazon-bedrock) | `BEDROCK_ACCESS_KEY_ID` and `BEDROCK_SECRET_ACCESS_KEY` | 3 | 1 |  |
| [Tencent Hunyuan](#tencent-hunyuan) | `TENCENT_SECRET_ID` and `TENCENT_SECRET_KEY` |  | 2 |  |
| [Tencent TokenHub](#tencent-tokenhub) | `TOKENHUB_API_KEY` | 15 | 28 | 4 |
| [Vidu](#vidu) | `VIDU_API_KEY` | 2 | 13 |  |
| [PixVerse](#pixverse) | `PIXVERSE_API_KEY` |  | 10 |  |
| [Tripo](#tripo) | `TRIPO_API_KEY` | 1 |  | 8 |
| [Meshy](#meshy) | `MESHY_API_KEY` |  |  | 12 |
| [PixelLab](#pixellab) | `PIXELLAB_API_KEY` | 6 |  |  |
| [Replicate](#replicate) | `REPLICATE_API_TOKEN` | 18 | 2 |  |
| [Fal](#fal) | `FAL_KEY` | 131 | 93 | 33 |
| All |  | 318 | 252 | 61 |

<!-- /overview -->

## Models for one job

<!-- jobs -->

| To | Models |
| --- | --- |
| Take the background away | `ideogram/remove-background`, `recraft/remove-background`, `pixellab/remove-background`, `fal/ideogram-remove-background`, `fal/pixelcut-remove-background`, `fal/bria-rmbg-2`, `fal/birefnet-v2`, `fal/bria-rmbg-3`, `fal/recraft-remove-background` |
| Give a picture another background | `ideogram/ideogram-3-replace-background`, `recraft/replace-background`, `fal/bria-replace-background`, `fal/ideogram-replace-background` |
| Make a picture larger at its sides | `recraft/outpaint`, `fal/flux-2-pro-outpaint`, `fal/bria-expand`, `fal/pixelcut-expand` |
| Select things in a picture | `fal/sam-3`, `fal/sam-3.1`, `fal/nano-banana-3-segment` |
| Show other sides of a thing | `tripo/multiview` |
| Pixel art at its own size | `pixellab/pixflux`, `pixellab/pixen`, `pixellab/bitforge`, `pixellab/image-to-pixelart` |
| Pictures at moments of a clip | `bfl/flux-3-video`, `xai/grok-imagine-video-1.5`, `pixverse/v5-multi-transition`, `replicate/flux-3-video`, `fal/flux-3-video`, `fal/flux-3-video-draft`, `fal/flux-3-max-video` |
| Make a clip longer | `bfl/flux-3-extend-video`, `xai/grok-imagine-extend-video`, `alibaba/happywan-extend-video`, `alibaba/happywan-prime-extend-video`, `fal/flux-3-extend-video`, `fal/flux-3-extend-video-draft`, `fal/veo-3.1-extend-video`, `fal/veo-3.1-fast-extend-video`, `fal/gemini-omni-flash-1.2-extend-video`, `fal/minimax-h3-max-turbo-extend-video`, `fal/pixverse-v6-extend-video`, `fal/vidu-q2-extend-video`, `fal/happy-wan-extend-video`, `fal/happy-wan-prime-extend-video`, `fal/grok-imagine-extend-video`, `fal/muse-video-2-extend-video` |
| Change a clip | `bfl/flux-3-edit-video`, `xai/grok-imagine-edit-video`, `alibaba/happywan-edit-video`, `alibaba/happywan-prime-edit-video`, `fal/luma-ray-3.2-edit-video`, `fal/wan-2.7-edit-video`, `fal/flux-3-edit-video`, `fal/kling-v4-edit-video`, `fal/kling-v4-flash-edit-video`, `fal/kling-o3-standard-edit-video`, `fal/kling-o3-pro-edit-video`, `fal/kling-o3-4k-edit-video`, `fal/gemini-omni-flash-1.1-edit-video`, `fal/gemini-omni-flash-1.2-edit-video`, `fal/happy-wan-edit-video`, `fal/happy-wan-prime-edit-video`, `fal/happy-horse-edit-video`, `fal/grok-imagine-edit-video`, `fal/muse-video-2-edit-video`, `fal/luma-ray-3.2-reframe-video`, `fal/bria-erase-video` |
| Make a part of a clip anew | `fal/ltx-2.3-retake-video` |
| A skeleton for a 3D model | `tripo/rig`, `meshy/rig`, `fal/meshy-rig`, `fal/hyper3d-rig` |
| An animation for a 3D model | `tripo/animate`, `meshy/animate` |
| New textures for a 3D model | `tripo/texture`, `tripo/texture-s1`, `meshy/meshy-7-retexture`, `meshy/meshy-n1-retexture`, `meshy/meshy-6-lite-retexture`, `fal/meshy-v7-retexture`, `fal/meshy-n1-retexture`, `fal/meshy-v6-lite-retexture`, `fal/seed3d-v3-texture`, `fal/trellis-2-retexture` |
| Rebuild a 3D model's surface | `meshy/remesh`, `fal/hyper3d-lowpoly-remesh` |
| Take a 3D model apart | `fal/hi3d-split`, `fal/hi3d-character-split` |

<!-- /jobs -->

## What is missing, and why

| | |
|---|---|
| Google's Veo, direct | Google shut its last Veo model on the Gemini API down on 2026-10-22. Its successor, `gemini-omni-1.2-flash`, speaks another API that LiteGen doesn't yet. fal, Runway and Leonardo resell Veo, and fal and Runway the Omni models. |
| Wan 3.0's edits of a clip, and MiniMax H3 Max's reframe on fal | Neither can be priced beforehand. Alibaba doesn't say how long a Wan 3.0 edit comes out, and H3 Max also bills the seconds its windows overlap, without saying how many. |
| Rodin, direct | Its API takes a Business plan, about $1,152 a year. fal resells it. |
| Midjourney | It has no API: only its website and Discord. |
| Pika | It has no API of its own. |
| Adobe Firefly | Its API comes with an enterprise contract and Adobe's own sign-in, not with a key. |

<!-- models -->

## OpenAI

Key: `OPENAI_API_KEY`. In requests: `openai/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `openai/gpt-image-2.5-sunburst` | GPT Image 2.5 Sunburst | pictures from words or pictures | $0.0132 |  |
| `openai/gpt-image-2.5-flare` | GPT Image 2.5 Flare | pictures from words or pictures | $0.0132 |  |
| `openai/gpt-image-2.6-sunburst` | GPT Image 2.6 Sunburst | pictures from words or pictures | $0.0435 |  |
| `openai/gpt-image-2.6-flare` | GPT Image 2.6 Flare | pictures from words or pictures | $0.0435 |  |
| `openai/gpt-image-2` | GPT Image 2 | pictures from words or pictures | $0.053 | until 2027-02-10, then `openai/gpt-image-2.6-sunburst` |

## Google

Key: `GOOGLE_API_KEY`. In requests: `google/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `google/gemini-nano-banana-3` | Gemini Nano Banana 3 | pictures from words or pictures | $0.0336 |  |
| `google/gemini-nano-banana-3-upscale` | Gemini Nano Banana 3 Upscale | changes a picture | $0.05208 |  |
| `google/gemini-3.1-flash-image` | Gemini 3.1 Flash Image (Nano Banana 2) | pictures from words or pictures | $0.067 | deprecated, rather `google/gemini-nano-banana-3` |
| `google/gemini-nano-banana-2.1` | Gemini Nano Banana 2.1 | pictures from words or pictures | $0.0336 |  |
| `google/gemini-3.1-flash-lite-image` | Gemini 3.1 Flash Lite Image (Nano Banana 2 Lite) | pictures from words or pictures | $0.0336 |  |
| `google/gemini-2.5-flash-image` | Gemini 2.5 Flash (image) | pictures from words or pictures | $0.039 | until 2027-03-15, then `google/gemini-3.1-flash-lite-image` |
| `google/gemini-3-pro-image` | Gemini 3 Pro (image) | pictures from words or pictures | $0.134 |  |

## Black Forest Labs

Key: `BFL_API_KEY`. In requests: `bfl/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `bfl/flux-pro-1.1` | FLUX 1.1 [pro] | pictures from words or pictures | $0.04 |  |
| `bfl/flux-dev` | FLUX.1 [dev] | pictures from words or pictures | $0.025 |  |
| `bfl/flux-pro-1.1-ultra` | FLUX 1.1 [pro] Ultra | pictures from words or pictures | $0.06 |  |
| `bfl/flux-kontext-pro` | FLUX.1 Kontext [pro] | pictures from words or pictures | $0.04 |  |
| `bfl/flux-kontext-max` | FLUX.1 Kontext [max] | pictures from words or pictures | $0.08 |  |
| `bfl/flux-pro-1.0-fill` | FLUX.1 Fill [pro] | changes a picture | $0.05 |  |
| `bfl/flux-2-pro` | FLUX.2 [pro] | pictures from words or pictures | $0.03 |  |
| `bfl/flux-2-max` | FLUX.2 [max] | pictures from words or pictures | $0.07 |  |
| `bfl/flux-2-klein-9b` | FLUX.2 [klein] 9B | pictures from words or pictures | $0.015 |  |
| `bfl/flux-2-klein-4b` | FLUX.2 [klein] 4B | pictures from words or pictures | $0.014 |  |
| `bfl/flux-2-flex` | FLUX.2 [flex] | pictures from words or pictures | $0.05 |  |
| `bfl/flux-3-image` | FLUX 3 Image | pictures from words or pictures | $0.048 |  |
| `bfl/flux-3-image-klein` | FLUX 3 Image Klein | pictures from words or pictures | $0.009 |  |
| `bfl/flux-3.1-image` | FLUX 3.1 Image | pictures from words or pictures | $0.03 |  |
| `bfl/flux-3.1-video` | FLUX 3.1 Video | video from words or pictures | $0.60 for 5 s |  |
| `bfl/flux-3-video` | FLUX 3 Video | video from words or pictures | $0.75 for 5 s |  |
| `bfl/flux-3-extend-video` | FLUX 3 Extend Video | makes a clip longer | $1.05 for 5 s |  |
| `bfl/flux-3-edit-video` | FLUX Video Edit | changes a clip | $0.15 |  |

## Ideogram

Key: `IDEOGRAM_API_KEY`. In requests: `ideogram/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `ideogram/ideogram-v3` | Ideogram 3.0 | pictures from words or pictures | $0.06 |  |
| `ideogram/ideogram-v3-turbo` | Ideogram 3.0 Turbo | pictures from words or pictures | $0.03 |  |
| `ideogram/ideogram-v3-quality` | Ideogram 3.0 Quality | pictures from words or pictures | $0.09 |  |
| `ideogram/ideogram-v4` | Ideogram 4.0 | pictures from words | $0.06 |  |
| `ideogram/ideogram-v4-turbo` | Ideogram 4.0 Turbo | pictures from words | $0.03 |  |
| `ideogram/ideogram-v4-quality` | Ideogram 4.0 Quality | pictures from words | $0.10 |  |
| `ideogram/ideogram-4-5-precise-edit` | Ideogram 4.5 Precise Edit | changes a picture | $0.06 |  |
| `ideogram/ideogram-4-5` | Ideogram 4.5 | pictures from words or pictures | $0.10 |  |
| `ideogram/ideogram-4-6` | Ideogram 4.6 | pictures from words or pictures | $0.06 |  |
| `ideogram/ideogram-4-6-precise-edit` | Ideogram 4.6 Precise Edit | changes a picture | $0.06 |  |
| `ideogram/ideogram-4-6-remix` | Ideogram 4.6 Remix | changes a picture | $0.10 |  |
| `ideogram/ideogram-4-5-remix` | Ideogram 4.5 Remix | changes a picture | $0.10 |  |
| `ideogram/ideogram-4-transparent` | Ideogram 4.0 Transparent | pictures from words | $0.06 |  |
| `ideogram/ideogram-3-transparent` | Ideogram 3.0 Transparent | pictures from words | $0.07 |  |
| `ideogram/ideogram-vector-1` | Ideogram Vector 1 | pictures from words or pictures | $0.16 |  |
| `ideogram/ideogram-vector-1-vectorize` | Ideogram Vectorizer | changes a picture | $0.10 |  |
| `ideogram/remove-background` | Ideogram Remove Background | takes a picture's background away | $0.01 |  |
| `ideogram/ideogram-3-replace-background` | Ideogram 3.0 Replace Background | gives a picture another background | $0.06 |  |
| `ideogram/nano-banana-2` | Nano Banana 2 (Ideogram) | pictures from words or pictures | $0.0672 |  |
| `ideogram/nano-banana-pro` | Nano Banana Pro (Ideogram) | pictures from words or pictures | $0.1344 |  |
| `ideogram/nano-banana-2-1` | Nano Banana 2.1 (Ideogram) | pictures from words or pictures | $0.0336 |  |
| `ideogram/nano-banana-3` | Nano Banana 3 (Ideogram) | pictures from words or pictures | $0.04 |  |
| `ideogram/seedream-5-5` | Seedream 5.5 (Ideogram) | pictures from words or pictures | $0.035 |  |
| `ideogram/p-image-ideogram` | P-Image Ideogram | pictures from words | $0.01 |  |
| `ideogram/kling-3-standard` | Kling 3.0 Standard (Ideogram) | video from words or pictures | $0.42 for 5 s |  |
| `ideogram/kling-4` | Kling 4.0 (Ideogram) | video from words or pictures | $2.35 for 10 s |  |
| `ideogram/minimax-h3` | MiniMax H3 (Ideogram) | video from words or pictures | $0.65 for 5 s |  |
| `ideogram/seedance-2` | Seedance 2.0 (Ideogram) | video from words or pictures | $0.80 for 5 s |  |
| `ideogram/seedance-2-5` | Seedance 2.5 (Ideogram) | video from words or pictures | $1.155 for 5 s |  |

## Recraft

Key: `RECRAFT_API_TOKEN`. In requests: `recraft/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `recraft/recraftv3` | Recraft V3 | pictures from words or pictures | $0.04 |  |
| `recraft/recraftv3_vector` | Recraft V3 Vector | pictures from words or pictures | $0.08 |  |
| `recraft/recraftv2` | Recraft V2 | pictures from words | $0.022 |  |
| `recraft/recraftv4_1` | Recraft V4.1 | pictures from words | $0.035 |  |
| `recraft/recraftv4_1_flash_v2` | Recraft V4.1 Flash V2 | pictures from words | $0.007 |  |
| `recraft/recraftv4_1_pro` | Recraft V4.1 Pro | pictures from words | $0.21 |  |
| `recraft/recraftv4_1_vector` | Recraft V4.1 Vector | pictures from words | $0.08 |  |
| `recraft/recraftv4_1_pro_vector` | Recraft V4.1 Pro Vector | pictures from words | $0.30 |  |
| `recraft/recraftv2_vector` | Recraft V2 Vector | pictures from words | $0.044 |  |
| `recraft/recraftv4` | Recraft V4 | pictures from words | $0.04 |  |
| `recraft/recraftv4_vector` | Recraft V4 Vector | pictures from words | $0.08 |  |
| `recraft/recraftv4_pro` | Recraft V4 Pro | pictures from words | $0.25 |  |
| `recraft/recraftv4_pro_vector` | Recraft V4 Pro Vector | pictures from words | $0.30 |  |
| `recraft/recraftv4_1_utility` | Recraft V4.1 Utility | pictures from words | $0.035 |  |
| `recraft/recraftv4_1_utility_vector` | Recraft V4.1 Utility Vector | pictures from words | $0.08 |  |
| `recraft/recraftv4_1_utility_pro` | Recraft V4.1 Utility Pro | pictures from words | $0.21 |  |
| `recraft/recraftv4_1_utility_pro_vector` | Recraft V4.1 Utility Pro Vector | pictures from words | $0.30 |  |
| `recraft/recraftv4_styles` | Recraft V4 Styles | pictures from words | $0.035 |  |
| `recraft/recraftv4_styles_vector` | Recraft V4 Styles Vector | pictures from words | $0.05 |  |
| `recraft/recraftv4_styles_pro` | Recraft V4 Styles Pro | pictures from words | $0.10 |  |
| `recraft/recraftv4_styles_pro_vector` | Recraft V4 Styles Pro Vector | pictures from words | $0.12 |  |
| `recraft/remove-background` | Recraft Remove Background | takes a picture's background away | $0.01 |  |
| `recraft/replace-background` | Recraft Replace Background | gives a picture another background | $0.04 |  |
| `recraft/inpaint` | Recraft Inpaint | changes a picture | $0.04 |  |
| `recraft/generate-background` | Recraft Generate Background | changes a picture | $0.04 |  |
| `recraft/outpaint` | Recraft Outpaint | changes a picture | $0.04 |  |
| `recraft/erase-region` | Recraft Erase Region | changes a picture | $0.002 |  |
| `recraft/vectorize` | Recraft Vectorize | changes a picture | $0.01 |  |
| `recraft/vectorize-pro` | Recraft Vectorizer Pro | changes a picture | $0.04 |  |
| `recraft/upscale-crisp` | Recraft Crisp Upscale | changes a picture | $0.004 |  |
| `recraft/upscale-creative` | Recraft Creative Upscale | changes a picture | $0.25 |  |
| `recraft/enhance-details` | Recraft Enhance Details | changes a picture | $0.21 |  |
| `recraft/remix` | Recraft Remix | changes a picture | $0.04 |  |

## Leonardo.Ai

Key: `LEONARDO_API_KEY`. In requests: `leonardo/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `leonardo/diffusion-xl` | Leonardo Diffusion XL | pictures from words or pictures | $0.02 |  |
| `leonardo/motion2` | Leonardo Motion 2.0 | video from pictures | $0.30 |  |
| `leonardo/veo3.1` | Leonardo Veo 3.1 | video from pictures | $2.50 for 8 s |  |
| `leonardo/veo3.1-fast` | Leonardo Veo 3.1 Fast | video from pictures | $2.50 for 8 s |  |
| `leonardo/kling2.5` | Leonardo Kling 2.5 Turbo | video from pictures | $1.00 for 5 s |  |

## Runway

Key: `RUNWAY_API_KEY`. In requests: `runway/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `runway/gen4_image` | Runway Gen-4 Image | pictures from words or pictures | $0.08 |  |
| `runway/gen4_image_turbo` | Runway Gen-4 Image Turbo | changes a picture | $0.02 |  |
| `runway/gpt_image_2` | GPT Image 2 (Runway) | pictures from words or pictures | $0.20 |  |
| `runway/gpt_image_2_5_flare` | GPT Image 2.5 Flare (Runway) | pictures from words or pictures | $0.11 |  |
| `runway/gpt_image_2_5_sunburst` | GPT Image 2.5 Sunburst (Runway) | pictures from words or pictures | $0.11 |  |
| `runway/gpt_image_2_6_flare` | GPT Image 2.6 Flare (Runway) | pictures from words or pictures | $0.11 |  |
| `runway/gpt_image_2_6_sunburst` | GPT Image 2.6 Sunburst (Runway) | pictures from words or pictures | $0.11 |  |
| `runway/gemini_2.5_flash` | Gemini 2.5 Flash Image (Runway) | pictures from words or pictures | $0.05 |  |
| `runway/gemini_image3_pro` | Gemini 3 Pro Image (Runway) | pictures from words or pictures | $0.20 |  |
| `runway/gemini_image3.1_flash` | Gemini 3.1 Flash Image (Runway) | pictures from words or pictures | $0.07 |  |
| `runway/gemini_image3.1_flash_lite` | Gemini 3.1 Flash Lite Image (Runway) | pictures from words or pictures | $0.04 |  |
| `runway/nano_banana_2.1` | Nano Banana 2.1 (Runway) | pictures from words or pictures | $0.04 |  |
| `runway/nano_banana_3` | Nano Banana 3 (Runway) | pictures from words or pictures | $0.04 |  |
| `runway/muse_image` | Muse Image (Runway) | pictures from words or pictures | $0.01 |  |
| `runway/muse_image_2` | Muse Image 2 (Runway) | pictures from words or pictures | $0.01 |  |
| `runway/krea_image_3` | Krea Image 3 (Runway) | pictures from words or pictures | $0.06 |  |
| `runway/minimax_h3_image` | MiniMax H3 Image (Runway) | pictures from words or pictures | $0.03 |  |
| `runway/seedream5.5` | Seedream 5.5 (Runway) | pictures from words or pictures | $0.02 |  |
| `runway/seedream5_pro` | Seedream 5.0 Pro (Runway) | pictures from words or pictures | $0.05 |  |
| `runway/seedream5_lite` | Seedream 5.0 Lite (Runway) | pictures from words or pictures | $0.04 |  |
| `runway/seedream5_flash` | Seedream 5.0 Flash (Runway) | pictures from words or pictures | $0.02 |  |
| `runway/grok_imagine_image_2` | Grok Imagine Image 2 (Runway) | pictures from words or pictures | $0.06 |  |
| `runway/bria_fibo_1_5` | Bria FIBO 1.5 (Runway) | pictures from words or pictures | $0.05 |  |
| `runway/bria_fibo_edit_1_5` | Bria FIBO Edit 1.5 (Runway) | changes a picture | $0.05 |  |
| `runway/ideogram_4_0` | Ideogram 4.0 (Runway) | pictures from words or pictures | $0.07 |  |
| `runway/ideogram_4_5` | Ideogram 4.5 (Runway) | pictures from words or pictures | $0.25 |  |
| `runway/ideogram_vector` | Ideogram Vector (Runway) | pictures from words or pictures | $0.17 |  |
| `runway/nano_banana_3_upscale` | Nano Banana 3 Upscale (Runway) | changes a picture | $0.06 |  |
| `runway/ideogram_vectorize` | Ideogram Vectorize (Runway) | changes a picture | $0.11 |  |
| `runway/gen4-turbo` | Runway Gen-4 Turbo | video from pictures | $0.25 for 5 s |  |
| `runway/gen4.5` | Runway Gen-4.5 | video from words or pictures | $0.60 for 5 s |  |
| `runway/veo3.1` | Veo 3.1 (Runway) | video from words or pictures | $3.20 for 8 s |  |
| `runway/veo3.1_fast` | Veo 3.1 Fast (Runway) | video from words or pictures | $1.20 for 8 s |  |
| `runway/gemini_omni_flash` | Gemini Omni Flash (Runway) | video from words or pictures | $0.50 for 5 s |  |
| `runway/gemini_omni_flash_1.1` | Gemini Omni Flash 1.1 (Runway) | video from words or pictures | $0.50 for 5 s |  |
| `runway/gemini_omni_flash_1.2` | Gemini Omni Flash 1.2 (Runway) | video from words or pictures | $0.35 for 5 s |  |
| `runway/kling2.5_turbo_pro` | Kling 2.5 Turbo Pro (Runway) | video from words or pictures | $0.60 for 5 s |  |
| `runway/kling3.0_standard` | Kling 3.0 Standard (Runway) | video from words or pictures | $0.65 for 5 s |  |
| `runway/kling3.0_pro` | Kling 3.0 Pro (Runway) | video from words or pictures | $0.85 for 5 s |  |
| `runway/kling3.0_4k` | Kling 3.0 4K (Runway) | video from words or pictures | $2.15 for 5 s |  |
| `runway/klingO3_standard` | Kling O3 Standard (Runway) | video from words or pictures | $0.65 for 5 s |  |
| `runway/klingO3_pro` | Kling O3 Pro (Runway) | video from words or pictures | $0.85 for 5 s |  |
| `runway/klingO3_4k` | Kling O3 4K (Runway) | video from words or pictures | $2.15 for 5 s |  |
| `runway/kling_4` | Kling 4.0 (Runway) | video from words or pictures | $2.35 for 10 s |  |
| `runway/kling_4_flash` | Kling 4.0 Flash (Runway) | video from words or pictures | $0.47 for 5 s |  |
| `runway/kling_4_5` | Kling 4.5 (Runway) | video from words or pictures | $1.23 for 5 s |  |
| `runway/hailuo3` | MiniMax H3 (Runway) | video from words or pictures | $0.50 for 5 s |  |
| `runway/h3_max` | MiniMax H3 Max (Runway) | video from words or pictures | $0.40 for 5 s |  |
| `runway/seedance2_6` | Seedance 2.6 (Runway) | video from words or pictures | $1.60 for 5 s |  |
| `runway/seedance2` | Seedance 2.0 (Runway) | video from words or pictures | $1.50 for 5 s |  |
| `runway/seedance2_fast` | Seedance 2.0 Fast (Runway) | video from words or pictures | $1.20 for 5 s |  |
| `runway/seedance2_mini` | Seedance 2.0 Mini (Runway) | video from words or pictures | $0.75 for 5 s |  |
| `runway/seedance2_5` | Seedance 2.5 (Runway) | video from words or pictures | $1.50 for 5 s |  |
| `runway/seedance2_5_flash` | Seedance 2.5 Flash (Runway) | video from words or pictures | $1.00 for 5 s |  |
| `runway/grok_imagine_1_5` | Grok Imagine Video 1.5 (Runway) | video from words or pictures | $0.80 for 5 s |  |
| `runway/grok_imagine_1_5_lite` | Grok Imagine Video 1.5 Lite (Runway) | video from words or pictures | $0.15 for 5 s |  |
| `runway/wan3` | Wan 3.0 (Runway) | video from words or pictures | $0.50 for 5 s |  |
| `runway/wan3_prime` | Wan 3.0 Prime (Runway) | video from words or pictures | $0.70 for 5 s |  |
| `runway/happywan` | HappyWan (Runway) | video from words or pictures | $1.00 for 5 s |  |
| `runway/happywan_prime` | HappyWan Prime (Runway) | video from words or pictures | $1.40 for 5 s |  |
| `runway/happyhorse_1_0` | HappyHorse 1.0 (Runway) | video from words or pictures | $0.75 for 5 s |  |
| `runway/pixverse_v7` | PixVerse V7 (Runway) | video from words or pictures | $0.3552 for 5 s |  |
| `runway/muse_video_2` | Muse Video 2 (Runway) | video from words | $0.80 for 10 s |  |
| `runway/trellis_2` | TRELLIS 2 (Runway) | 3D from a picture | $0.30 |  |
| `runway/tripo3d_h3_1` | Tripo H3.1 (Runway) | 3D from words, a picture or several sides | $0.20 |  |
| `runway/tripo3d_h3_5` | Tripo H3.5 (Runway) | 3D from words, a picture or several sides | $0.40 |  |
| `runway/hunyuan_3d_3_1_pro` | Hunyuan 3D 3.1 Pro (Runway) | 3D from words, a picture or several sides | $0.38 |  |

## Luma

Key: `LUMA_API_KEY`. In requests: `luma/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `luma/photon-1` | Luma Photon | pictures from words or pictures | $0.015 |  |
| `luma/photon-flash-1` | Luma Photon Flash | pictures from words or pictures | $0.002 |  |
| `luma/dream-machine` | Luma Dream Machine | video from words or pictures | $0.35 |  |
| `luma/ray-2` | Luma Ray 2 | video from words or pictures | $0.40 |  |
| `luma/ray-flash-2` | Luma Ray Flash 2 | video from words or pictures | $0.20 |  |

## Kling

Key: `KLING_API_KEY`. In requests: `kling/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `kling/kling-v2-1` | Kling Image v2.1 | pictures from words or pictures | $0.014 |  |
| `kling/kling-v3` | Kling Image v3 | pictures from words or pictures | $0.028 |  |
| `kling/kling-v4` | Kling Image v4 | pictures from words or pictures | $0.063 |  |
| `kling/kling-v3-omni` | Kling Image v3 Omni | pictures from words or pictures | $0.028 |  |
| `kling/kling-image-o1` | Kling Image O1 | pictures from words or pictures | $0.028 |  |
| `kling/video-kling-v2-5-turbo` | Kling Video v2.5 Turbo | video from words or pictures | $0.21 for 5 s |  |
| `kling/video-kling-v2-6` | Kling Video v2.6 | video from words or pictures | $0.21 for 5 s |  |
| `kling/video-kling-v3` | Kling Video v3 | video from words or pictures | $0.42 for 5 s |  |
| `kling/video-kling-v3-turbo` | Kling Video v3 Turbo | video from words or pictures | $0.56 for 5 s |  |
| `kling/video-kling-v3-omni` | Kling Video v3 Omni | video from words or pictures | $0.42 for 5 s |  |
| `kling/video-kling-o1` | Kling Video O1 | video from words or pictures | $0.42 for 5 s |  |
| `kling/video-kling-v4` | Kling Video v4 | video from words or pictures | $2.35 for 10 s |  |
| `kling/video-kling-v4-flash` | Kling Video v4 Flash | video from words or pictures | $0.94 for 10 s |  |
| `kling/video-kling-v4-5-preview` | Kling Video v4.5 Preview | video from words or pictures | $7.38 for 30 s |  |

## MiniMax

Key: `MINIMAX_API_KEY`. In requests: `minimax/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `minimax/image-01` | MiniMax image-01 | pictures from words or pictures | $0.0035 |  |
| `minimax/image-01-live` | MiniMax image-01-live | pictures from words or pictures | $0.0035 |  |
| `minimax/MiniMax-H3-Image` | MiniMax H3 Image | pictures from words or pictures | $0.06879 |  |
| `minimax/MiniMax-H3-Image-Highspeed` | MiniMax H3 Image Highspeed | pictures from words or pictures | $0.13001 |  |
| `minimax/MiniMax-Hailuo-02` | MiniMax Hailuo 02 | video from words or pictures | $0.28 for 6 s |  |
| `minimax/MiniMax-Hailuo-2.3` | MiniMax Hailuo 2.3 | video from words or pictures | $0.28 for 6 s |  |
| `minimax/MiniMax-Hailuo-2.3-Fast` | MiniMax Hailuo 2.3 Fast | video from pictures | $0.19 for 6 s |  |
| `minimax/T2V-01` | MiniMax T2V-01 | video from words | $0.43 for 6 s |  |
| `minimax/T2V-01-Director` | MiniMax T2V-01 Director | video from words | $0.43 for 6 s |  |
| `minimax/I2V-01` | MiniMax I2V-01 | video from pictures | $0.43 for 6 s |  |
| `minimax/I2V-01-live` | MiniMax I2V-01 Live | video from pictures | $0.43 for 6 s |  |
| `minimax/I2V-01-Director` | MiniMax I2V-01 Director | video from pictures | $0.43 for 6 s |  |
| `minimax/S2V-01` | MiniMax S2V-01 | video from pictures | $0.65 for 6 s |  |
| `minimax/MiniMax-H3` | MiniMax H3 | video from words or pictures | $0.40 for 5 s |  |
| `minimax/MiniMax-H3-Max` | MiniMax H3 Max | video from words or pictures | $0.40 for 5 s |  |
| `minimax/MiniMax-H3-Highspeed` | MiniMax H3 Highspeed | video from words or pictures | $0.30 for 5 s |  |
| `minimax/MiniMax-H3-Lite` | MiniMax H3 Lite | video from words or pictures | $0.20 for 5 s |  |
| `minimax/MiniMax-H3-Max-Turbo` | MiniMax H3 Max Turbo | video from words or pictures | $0.20 for 5 s |  |
| `minimax/MiniMax-H3-MG` | MiniMax H3 MG | video from words or pictures | $0.20 for 5 s |  |
| `minimax/MiniMax-H3-NC` | MiniMax H3 NC | video from words or pictures | $0.15 for 5 s |  |

## ByteDance

Key: `ARK_API_KEY` or `BYTEDANCE_API_KEY`. In requests: `bytedance/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `bytedance/seedream-4-0-250828` | Seedream 4.0 | pictures from words or pictures | $0.03 |  |
| `bytedance/seedream-5-0-lite-260128` | Seedream 5.0 Lite | pictures from words or pictures | $0.035 |  |
| `bytedance/seedream-4-5-251128` | Seedream 4.5 | pictures from words or pictures | $0.04 |  |
| `bytedance/dola-seedream-5-5-261028` | Seedream 5.5 | pictures from words or pictures | $0.035 |  |
| `bytedance/dola-seedream-5-0-pro-260628` | Seedream 5.0 Pro | pictures from words or pictures | $0.09 |  |
| `bytedance/dola-seedream-5-0-flash-260915` | Seedream 5.0 Flash | pictures from words or pictures | $0.018 |  |
| `bytedance/doubao-seedance-1-0-pro-250528` | Seedance 1.0 Pro | video from words or pictures | $0.612 for 5 s |  |
| `bytedance/seedance-1-0-pro-fast-251015` | Seedance 1.0 Pro Fast | video from words or pictures | $0.2448 for 5 s |  |
| `bytedance/dreamina-seedance-2-0-mini-260615` | Seedance 2.0 Mini | video from words or pictures | $0.378 for 5 s |  |
| `bytedance/dreamina-seedance-2-0-fast-260128` | Seedance 2.0 Fast | video from words or pictures | $0.6048 for 5 s |  |
| `bytedance/dreamina-seedance-2-0-260128` | Seedance 2.0 | video from words or pictures | $0.756 for 5 s |  |
| `bytedance/dreamina-seedance-2-6-261215` | Seedance 2.6 | video from words or pictures | $1.2636 for 5 s |  |
| `bytedance/dreamina-seedance-2-6-flash-261215` | Seedance 2.6 Flash | video from words or pictures | $0.5076 for 5 s |  |
| `bytedance/dreamina-seedance-2-5-260628` | Seedance 2.5 | video from words or pictures | $1.1556 for 5 s |  |
| `bytedance/dreamina-seedance-2-5-flash-261115` | Seedance 2.5 Flash | video from words or pictures | $0.756 for 5 s |  |

## xAI

Key: `XAI_API_KEY` or `GROK_API_KEY`. In requests: `xai/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `xai/grok-imagine-image-2.0` | Grok Imagine Image 2.0 | pictures from words or pictures | $0.04 |  |
| `xai/grok-imagine-image` | Grok Imagine Image | pictures from words or pictures | $0.02 |  |
| `xai/grok-imagine-video-1.5` | Grok Imagine Video 1.5 | video from words or pictures | $0.64 for 8 s |  |
| `xai/grok-imagine-video-1.5-lite` | Grok Imagine Video 1.5 Lite | video from words or pictures | $0.16 for 8 s |  |
| `xai/grok-imagine-video` | Grok Imagine Video | video from words or pictures | $0.40 for 8 s |  |
| `xai/grok-imagine-edit-video` | Grok Imagine Edit Video | changes a clip | $0.30 |  |
| `xai/grok-imagine-extend-video` | Grok Imagine Extend Video | makes a clip longer | $0.35 for 6 s |  |

## Alibaba Cloud

Key: `DASHSCOPE_API_KEY`. In requests: `alibaba/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `alibaba/qwen-image-3.0-pro` | Qwen-Image 3.0 Pro | pictures from words or pictures | $0.04 |  |
| `alibaba/qwen-image-3.0` | Qwen-Image 3.0 | pictures from words or pictures | $0.03 |  |
| `alibaba/qwen-image-2.1-pro` | Qwen-Image 2.1 Pro | pictures from words or pictures | $0.04 |  |
| `alibaba/qwen-image-2.1-turbo` | Qwen-Image 2.1 Turbo | pictures from words or pictures | $0.016 |  |
| `alibaba/qwen-image-2.0-pro` | Qwen-Image 2.0 Pro | pictures from words or pictures | $0.075 |  |
| `alibaba/qwen-image-2.0` | Qwen-Image 2.0 | pictures from words or pictures | $0.035 |  |
| `alibaba/wan2.7-image-pro` | Wan 2.7 Image Pro | pictures from words or pictures | $0.075 |  |
| `alibaba/wan2.7-image` | Wan 2.7 Image | pictures from words or pictures | $0.03 |  |
| `alibaba/z-image-turbo` | Z-Image Turbo | pictures from words | $0.015 |  |
| `alibaba/vidu-image` | Vidu Image (Alibaba) | pictures from words or pictures | $0.10 |  |
| `alibaba/happywan` | HappyWan | video from words or pictures | $1.00 for 5 s | [needs `workspace_id`](provider-config.md#what-a-model-needs-beside-the-key) |
| `alibaba/happywan-prime` | HappyWan Prime | video from words or pictures | $1.40 for 5 s | [needs `workspace_id`](provider-config.md#what-a-model-needs-beside-the-key) |
| `alibaba/happywan-edit-video` | HappyWan Edit Video | changes a clip | $2.00 | [needs `workspace_id`](provider-config.md#what-a-model-needs-beside-the-key) |
| `alibaba/happywan-extend-video` | HappyWan Extend Video | makes a clip longer | $2.00 for 5 s | [needs `workspace_id`](provider-config.md#what-a-model-needs-beside-the-key) |
| `alibaba/happywan-prime-edit-video` | HappyWan Prime Edit Video | changes a clip | $2.24 | [needs `workspace_id`](provider-config.md#what-a-model-needs-beside-the-key) |
| `alibaba/happywan-prime-extend-video` | HappyWan Prime Extend Video | makes a clip longer | $2.24 for 5 s | [needs `workspace_id`](provider-config.md#what-a-model-needs-beside-the-key) |
| `alibaba/wan3.0-video` | Wan 3.0 | video from words or pictures | $1.00 for 5 s |  |
| `alibaba/wan3.0-video-prime` | Wan 3.0 Prime | video from words or pictures | $1.40 for 5 s |  |
| `alibaba/happyhorse-1.1` | HappyHorse 1.1 | video from words or pictures | $0.90 for 5 s |  |
| `alibaba/wan2.7-video` | Wan 2.7 | video from words or pictures | $0.75 for 5 s |  |
| `alibaba/pixverse-v6` | PixVerse V6 (Alibaba) | video from words or pictures | $0.16 for 5 s |  |
| `alibaba/viduq3-mix` | Vidu Q3 Mix (Alibaba) | video from pictures | $0.60 for 5 s |  |
| `alibaba/viduq3-ad` | Vidu Q3 Ad (Alibaba) | video from pictures | $0.625 for 5 s |  |
| `alibaba/viduq2-pro-fast` | Vidu Q2 Pro Fast (Alibaba) | video from pictures | $0.08 for 5 s |  |

## Amazon Bedrock

Key: `BEDROCK_ACCESS_KEY_ID` and `BEDROCK_SECRET_ACCESS_KEY`. In requests: `bedrock/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `bedrock/stability.sd3-5-large-v1:0` | Stable Diffusion 3.5 Large (Bedrock) | pictures from words or pictures | $0.08 | until 2027-05-09 |
| `bedrock/stability.stable-image-core-v1:1` | Stable Image Core (Bedrock) | pictures from words | $0.04 | until 2027-05-09 |
| `bedrock/stability.stable-image-ultra-v1:1` | Stable Image Ultra (Bedrock) | pictures from words or pictures | $0.14 | until 2027-05-09 |
| `bedrock/luma.ray-v2:0` | Luma Ray 2 (Bedrock) | video from words or pictures | $7.50 for 5 s | [needs `s3_output_uri`](provider-config.md#what-a-model-needs-beside-the-key) |

## Tencent Hunyuan

Key: `TENCENT_SECRET_ID` and `TENCENT_SECRET_KEY`. In requests: `hunyuan/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `hunyuan/hunyuan-video` | Hunyuan Video | video from words or pictures | $0.268 for 5 s | deprecated, rather `tokenhub/hy-video-v1.5` |
| `hunyuan/hunyuan-video-i2v` | Hunyuan Video I2V | video from pictures | $0.894 for 5 s | deprecated, rather `tokenhub/hy-video-v1.5` |

## Tencent TokenHub

Key: `TOKENHUB_API_KEY`. In requests: `tokenhub/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `tokenhub/hy-image-v3.5-preview` | Hy-Image 3.5 Preview | pictures from words or pictures | $0.0225 |  |
| `tokenhub/hy-image-v3.5` | Hy-Image 3.5 | pictures from words or pictures | $0.03 |  |
| `tokenhub/seedream-image-v5.5` | Seedream 5.5 (TokenHub) | pictures from words or pictures | $0.0345 |  |
| `tokenhub/seedream-image-v5.0-pro` | Seedream 5.0 Pro (TokenHub) | pictures from words or pictures | $0.0899 |  |
| `tokenhub/seedream-image-v5.0-flash` | Seedream 5.0 Flash (TokenHub) | pictures from words or pictures | $0.018 |  |
| `tokenhub/kling-image-v3` | Kling Image 3.0 (TokenHub) | pictures from words or pictures | $0.03 |  |
| `tokenhub/kling-image-o1` | Kling Image O1 (TokenHub) | pictures from words or pictures | $0.03 |  |
| `tokenhub/kling-image-v3-omni` | Kling Image 3.0 Omni (TokenHub) | pictures from words or pictures | $0.03 |  |
| `tokenhub/kling-image-v4` | Kling Image 4.0 (TokenHub) | pictures from words or pictures | $0.0599 |  |
| `tokenhub/kling-image-v4-long` | Kling Image 4.0 Long (TokenHub) | pictures from words or pictures | $0.5245 |  |
| `tokenhub/vidu-image-q2` | Vidu Image Q2 (TokenHub) | pictures from words or pictures | $0.0281 |  |
| `tokenhub/minimax-image-h3` | MiniMax H3-Image (TokenHub) | pictures from words or pictures | $0.0678 |  |
| `tokenhub/minimax-image-h3-highspeed` | MiniMax H3-Image Highspeed (TokenHub) | pictures from words or pictures | $0.1281 |  |
| `tokenhub/hidream-image-o1-1.5` | HiDream O1 Image 1.5 (TokenHub) | pictures from words | $0.0899 |  |
| `tokenhub/hidream-image-o1-1.5-edit` | HiDream O1 Image Edit 1.5 (TokenHub) | changes a picture | $0.0974 |  |
| `tokenhub/kling-video-v3-omni` | Kling Video 3.0 Omni (TokenHub) | video from words or pictures | $0.4495 for 5 s |  |
| `tokenhub/kling-video-o1` | Kling Video O1 (TokenHub) | video from words or pictures | $0.4495 for 5 s |  |
| `tokenhub/hy-video-v1.5` | Hy-Video 1.5 | video from words or pictures | $0.2248 for 5 s |  |
| `tokenhub/wand-vega-video-1.0-lite` | WAND-Vega Video 1.0 Lite | video from words or pictures | $0.281 for 5 s |  |
| `tokenhub/kling-video-v2.5-turbo` | Kling Video 2.5 Turbo (TokenHub) | video from words or pictures | $0.225 for 5 s |  |
| `tokenhub/kling-video-v2.6` | Kling Video 2.6 (TokenHub) | video from words or pictures | $0.225 for 5 s |  |
| `tokenhub/kling-video-v3` | Kling Video 3.0 (TokenHub) | video from words or pictures | $0.4495 for 5 s |  |
| `tokenhub/kling-video-v3-turbo` | Kling Video 3.0 Turbo (TokenHub) | video from words or pictures | $0.5995 for 5 s |  |
| `tokenhub/kling-video-v4` | Kling Video 4.0 (TokenHub) | video from words or pictures | $1.124 for 5 s |  |
| `tokenhub/kling-video-v4-flash` | Kling Video 4.0 Flash (TokenHub) | video from words or pictures | $0.4495 for 5 s |  |
| `tokenhub/minimax-video-v2.3` | MiniMax Hailuo 2.3 (TokenHub) | video from words or pictures | $0.2997 for 6 s |  |
| `tokenhub/minimax-video-v2.3-fast` | MiniMax Hailuo 2.3 Fast (TokenHub) | video from pictures | $0.2023 for 6 s |  |
| `tokenhub/minimax-video-h3` | MiniMax H3 (TokenHub) | video from words or pictures | $0.3745 for 5 s |  |
| `tokenhub/minimax-video-h3-max` | MiniMax H3 Max (TokenHub) | video from words or pictures | $0.3745 for 5 s |  |
| `tokenhub/minimax-video-h3-highspeed` | MiniMax H3 Highspeed (TokenHub) | video from words or pictures | $0.2995 for 5 s |  |
| `tokenhub/minimax-video-h3-lite` | MiniMax H3 Lite (TokenHub) | video from words or pictures | $0.195 for 5 s |  |
| `tokenhub/pixverse-video-v6.0` | PixVerse V6 (TokenHub) | video from words or pictures | $0.154 for 5 s |  |
| `tokenhub/pixverse-video-v6.0-max` | PixVerse V6 Max (TokenHub) | video from words or pictures | $0.198 for 5 s |  |
| `tokenhub/pixverse-video-c1` | PixVerse C1 (TokenHub) | video from words or pictures | $0.176 for 5 s |  |
| `tokenhub/pixverse-video-v5.6` | PixVerse V5.6 (TokenHub) | video from words or pictures | $0.154 for 5 s |  |
| `tokenhub/vidu-video-q4-preview` | Vidu Q4 Preview (TokenHub) | video from pictures | $0.445 for 5 s |  |
| `tokenhub/vidu-video-q3-pro` | Vidu Q3 Pro (TokenHub) | video from words or pictures | $0.4685 for 5 s |  |
| `tokenhub/vidu-video-q3-turbo` | Vidu Q3 Turbo (TokenHub) | video from words or pictures | $0.281 for 5 s |  |
| `tokenhub/vidu-video-q3` | Vidu Q3 (TokenHub) | video from pictures | $0.281 for 5 s |  |
| `tokenhub/vidu-video-q2` | Vidu Q2 (TokenHub) | video from words or pictures | $0.1638 for 5 s |  |
| `tokenhub/vidu-video-q2-pro` | Vidu Q2 Pro (TokenHub) | video from pictures | $0.2574 for 5 s |  |
| `tokenhub/vidu-video-q2-turbo` | Vidu Q2 Turbo (TokenHub) | video from pictures | $0.2246 for 5 s |  |
| `tokenhub/magi-video-v2` | MAGI Video 2 (TokenHub) | video from words or pictures | $0.3745 for 5 s |  |
| `tokenhub/hy-3d-3.6` | Hy3D 3.6 (TokenHub) | 3D from words, a picture or several sides | $0.8992 |  |
| `tokenhub/hy-3d-3.6-flash` | Hy3D 3.6 Flash (TokenHub) | 3D from words, a picture or several sides | $0.5395 |  |
| `tokenhub/hy-3d-polygen-image-3.0` | Hy3D PolyGen Image 3.0 (TokenHub) | 3D from a picture | $0.1798 |  |
| `tokenhub/hy-3d-polygen-flash-image-3.0` | Hy3D PolyGen Flash Image 3.0 (TokenHub) | 3D from a picture | $0.1439 |  |

## Vidu

Key: `VIDU_API_KEY`. In requests: `vidu/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `vidu/image-viduq2` | Vidu Q2 Image | pictures from words or pictures | $0.03 |  |
| `vidu/image-viduq1` | Vidu Q1 Image | changes a picture | $0.10 |  |
| `vidu/viduq1` | Vidu Q1 | video from words or pictures | $0.40 for 5 s |  |
| `vidu/vidu2.0` | Vidu 2.0 | video from pictures | $0.20 for 4 s |  |
| `vidu/viduq2-pro` | Vidu Q2 Pro | video from pictures | $0.275 for 5 s |  |
| `vidu/viduq3-turbo` | Vidu Q3 Turbo | video from words or pictures | $0.30 for 5 s |  |
| `vidu/viduq3-pro` | Vidu Q3 Pro | video from words or pictures | $0.50 for 5 s |  |
| `vidu/viduq2-pro-fast` | Vidu Q2 Pro Fast | video from pictures | $0.08 for 5 s |  |
| `vidu/viduq4-preview` | Vidu Q4 Preview | video from words or pictures | $0.40 for 5 s |  |
| `vidu/viduq3` | Vidu Q3 | video from pictures | $0.30 for 5 s |  |
| `vidu/viduq3-mix` | Vidu Q3 Mix | video from pictures | $0.60 for 5 s |  |
| `vidu/viduq3-pro-fast` | Vidu Q3 Pro Fast | video from pictures | $0.30 for 5 s |  |
| `vidu/viduq2` | Vidu Q2 | video from words | $0.175 for 5 s |  |
| `vidu/viduq2-turbo` | Vidu Q2 Turbo | video from pictures | $0.24 for 5 s |  |
| `vidu/viduq1-classic` | Vidu Q1 Classic | video from pictures | $0.40 for 5 s |  |

## PixVerse

Key: `PIXVERSE_API_KEY`. In requests: `pixverse/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `pixverse/v4.5` | PixVerse v4.5 | video from words or pictures | $0.20 for 5 s |  |
| `pixverse/v5` | PixVerse v5 | video from words or pictures | $0.20 for 5 s |  |
| `pixverse/v5-multi-transition` | PixVerse v5 Multi-Transition | video from pictures | $0.20 |  |
| `pixverse/v3.5` | PixVerse v3.5 | video from words or pictures | $0.20 for 5 s |  |
| `pixverse/v6` | PixVerse V6 | video from words or pictures | $0.1555555 for 5 s |  |
| `pixverse/c1` | PixVerse C1 | video from words or pictures | $0.177778 for 5 s |  |
| `pixverse/v6-max` | PixVerse V6 Max | video from words or pictures | $0.20 for 5 s |  |
| `pixverse/v7` | PixVerse V7 | video from words or pictures | $0.35555556 for 5 s |  |
| `pixverse/v5.6` | PixVerse V5.6 | video from words or pictures | $0.1555556 for 5 s |  |
| `pixverse/v5.5` | PixVerse V5.5 | video from words or pictures | $0.20 for 5 s |  |

## Tripo

Key: `TRIPO_API_KEY`. In requests: `tripo/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `tripo/multiview` | Tripo Image to Multiview | other sides of what a picture shows | $0.10 |  |
| `tripo/rig` | Tripo Auto Rig | gives a 3D model a skeleton | $0.25 |  |
| `tripo/animate` | Tripo Animation Retarget | moves a 3D model that has one | $0.10 |  |
| `tripo/h3.5` | Tripo H3.5 | 3D from words, a picture or several sides | $0.40 |  |
| `tripo/h3.1` | Tripo H3.1 | 3D from words, a picture or several sides | $0.20 |  |
| `tripo/p2` | Tripo P2 | 3D from words, a picture or several sides | $1.10 |  |
| `tripo/p1` | Tripo P1 | 3D from words, a picture or several sides | $0.40 |  |
| `tripo/texture` | Tripo Texture v3.5 | paints a 3D model anew | $0.10 |  |
| `tripo/texture-s1` | Tripo Texture S1 | paints a 3D model anew | $0.10 |  |

## Meshy

Key: `MESHY_API_KEY`. In requests: `meshy/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `meshy/rig` | Meshy Auto Rig | gives a 3D model a skeleton | $0.10 |  |
| `meshy/animate` | Meshy Animation | moves a 3D model that has one | $0.06 |  |
| `meshy/meshy-7.5` | Meshy 7.5 | 3D from words, a picture or several sides | $0.60 |  |
| `meshy/meshy-7.1` | Meshy 7.1 | 3D from words, a picture or several sides | $0.60 |  |
| `meshy/meshy-6-lite` | Meshy 6 Lite | 3D from words, a picture or several sides | $0.30 |  |
| `meshy/meshy-t3-preview` | Meshy T3 Preview | 3D from words or a picture | $0.40 |  |
| `meshy/meshy-t2.5` | Meshy T2.5 | 3D from words or a picture | $0.30 |  |
| `meshy/meshy-t2` | Meshy T2 | 3D from words or a picture | $0.30 |  |
| `meshy/meshy-7-retexture` | Meshy 7 Retexture | paints a 3D model anew | $0.20 |  |
| `meshy/meshy-n1-retexture` | Meshy N1 Retexture | paints a 3D model anew | $0.20 |  |
| `meshy/meshy-6-lite-retexture` | Meshy 6 Lite Retexture | paints a 3D model anew | $0.20 |  |
| `meshy/remesh` | Meshy Remesh | rebuilds a 3D model's surface | $0.10 |  |

## PixelLab

Key: `PIXELLAB_API_KEY`. In requests: `pixellab/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `pixellab/pixflux` | PixelLab Pixflux | pictures from words or pictures | $0.00793 |  |
| `pixellab/pixen` | PixelLab Pixen | pictures from words | $0.00718 |  |
| `pixellab/bitforge` | PixelLab Bitforge | pictures from words or pictures | $0.00716 |  |
| `pixellab/inpaint` | PixelLab Inpaint | changes a picture | $0.01122 |  |
| `pixellab/remove-background` | PixelLab Remove Background | takes a picture's background away | $0.00593 |  |
| `pixellab/image-to-pixelart` | PixelLab Image to Pixel Art | changes a picture | $0.01164 |  |

## Replicate

Key: `REPLICATE_API_TOKEN`. In requests: `replicate/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `replicate/flux-pro` | Flux Pro | pictures from words | $0.055 |  |
| `replicate/flux-1.1-pro` | Flux 1.1 Pro | pictures from words | $0.04 |  |
| `replicate/flux-dev` | Flux Dev | pictures from words or pictures | $0.025 |  |
| `replicate/flux-schnell` | Flux Schnell | pictures from words | $0.003 |  |
| `replicate/flux-3-image` | FLUX 3 Image (Replicate) | pictures from words or pictures | $0.048 |  |
| `replicate/flux-3.1-image` | FLUX 3.1 Image (Replicate) | pictures from words or pictures | $0.03 |  |
| `replicate/flux-2-pro` | FLUX.2 [pro] (Replicate) | pictures from words or pictures | $0.03 |  |
| `replicate/flux-2-max` | FLUX.2 [max] (Replicate) | pictures from words or pictures | $0.07 |  |
| `replicate/flux-2-flex` | FLUX.2 [flex] (Replicate) | pictures from words or pictures | $0.06 |  |
| `replicate/flux-2-dev` | FLUX.2 [dev] (Replicate) | pictures from words or pictures | $0.012 |  |
| `replicate/flux-2-klein-9b` | FLUX.2 [klein] 9B (Replicate) | pictures from words or pictures | $0.015 |  |
| `replicate/flux-2-klein-4b` | FLUX.2 [klein] 4B (Replicate) | pictures from words or pictures | $0.001 |  |
| `replicate/flux-kontext-pro` | FLUX.1 Kontext [pro] (Replicate) | pictures from words or pictures | $0.04 |  |
| `replicate/flux-kontext-max` | FLUX.1 Kontext [max] (Replicate) | pictures from words or pictures | $0.08 |  |
| `replicate/flux-1.1-pro-ultra` | FLUX1.1 [pro] ultra (Replicate) | pictures from words or pictures | $0.06 |  |
| `replicate/flux-fill-pro` | FLUX.1 Fill [pro] (Replicate) | changes a picture | $0.05 |  |
| `replicate/sdxl` | SDXL on Replicate | pictures from words or pictures | $0.005 |  |
| `replicate/sd3` | SD3 on Replicate | pictures from words | $0.035 |  |
| `replicate/video` | Replicate Video (generic) | video from words | $0.10 |  |
| `replicate/flux-3-video` | FLUX 3 Video (Replicate) | video from words or pictures | $0.85 for 5 s |  |

## Fal

Key: `FAL_KEY`. In requests: `fal/…`.

| Model | Name | What it does | Price |  |
| --- | --- | --- | --- | --- |
| `fal/flux-pro` | Flux Pro (Fal) | pictures from words | $0.04 |  |
| `fal/flux-kontext-pro` | FLUX.1 Kontext [pro] (Fal) | pictures from words or pictures | $0.04 |  |
| `fal/flux-kontext-max` | FLUX.1 Kontext [max] (Fal) | pictures from words or pictures | $0.08 |  |
| `fal/flux-pro-1.1-ultra` | FLUX1.1 [pro] Ultra (Fal) | pictures from words | $0.06 |  |
| `fal/flux-pro-1.1-redux` | FLUX1.1 [pro] Redux (Fal) | changes a picture | $0.05 |  |
| `fal/flux-pro-1.1-ultra-redux` | FLUX1.1 [pro] Ultra Redux (Fal) | changes a picture | $0.2113536 |  |
| `fal/flux-pro-fill` | FLUX.1 [pro] Fill (Fal) | changes a picture | $0.05 |  |
| `fal/flux-pro-erase` | FLUX.1 [pro] Erase (Fal) | changes a picture | $0.042 |  |
| `fal/flux-pro-vto` | FLUX Virtual Try-On [pro] (Fal) | changes a picture | $0.0475 |  |
| `fal/flux-dev` | Flux Dev (Fal) | pictures from words | $0.025 |  |
| `fal/flux-2` | FLUX.2 [dev] (Fal) | pictures from words or pictures | $0.012 |  |
| `fal/flux-2-turbo` | FLUX.2 [dev] Turbo (Fal) | pictures from words or pictures | $0.008 |  |
| `fal/flux-2-flash` | FLUX.2 [dev] Flash (Fal) | pictures from words or pictures | $0.005 |  |
| `fal/flux-2-pro` | FLUX.2 [pro] (Fal) | pictures from words or pictures | $0.03 |  |
| `fal/flux-2-max` | FLUX.2 [max] (Fal) | pictures from words or pictures | $0.07 |  |
| `fal/flux-2-flex` | FLUX.2 [flex] (Fal) | pictures from words or pictures | $0.05 |  |
| `fal/flux-2-pro-outpaint` | FLUX.2 [pro] Outpaint (Fal) | changes a picture | $0.045 |  |
| `fal/flux-2-klein-4b` | FLUX.2 [klein] 4B (Fal) | pictures from words or pictures | $0.005 |  |
| `fal/flux-2-klein-9b` | FLUX.2 [klein] 9B (Fal) | pictures from words or pictures | $0.006 |  |
| `fal/flux-2-klein-4b-base` | FLUX.2 [klein] 4B Base (Fal) | pictures from words or pictures | $0.009 |  |
| `fal/flux-2-klein-9b-base` | FLUX.2 [klein] 9B Base (Fal) | pictures from words or pictures | $0.011 |  |
| `fal/flux-schnell` | Flux Schnell (Fal) | pictures from words | $0.003 |  |
| `fal/sdxl` | SDXL (Fal) | pictures from words | $0.015 |  |
| `fal/recraft-v3` | Recraft V3 (Fal) | pictures from words or pictures | $0.04 |  |
| `fal/recraft-v4` | Recraft V4 (Fal) | pictures from words | $0.04 |  |
| `fal/recraft-v4-pro` | Recraft V4 Pro (Fal) | pictures from words | $0.25 |  |
| `fal/recraft-v4-vector` | Recraft V4 Vector (Fal) | pictures from words | $0.08 |  |
| `fal/recraft-v4-pro-vector` | Recraft V4 Pro Vector (Fal) | pictures from words | $0.30 |  |
| `fal/recraft-v4.1` | Recraft V4.1 (Fal) | pictures from words | $0.035 |  |
| `fal/recraft-v4.1-pro` | Recraft V4.1 Pro (Fal) | pictures from words | $0.21 |  |
| `fal/recraft-v4.1-vector` | Recraft V4.1 Vector (Fal) | pictures from words | $0.08 |  |
| `fal/recraft-v4.1-pro-vector` | Recraft V4.1 Pro Vector (Fal) | pictures from words | $0.30 |  |
| `fal/recraft-v4.1-utility` | Recraft V4.1 Utility (Fal) | pictures from words | $0.035 |  |
| `fal/recraft-v4.1-utility-pro` | Recraft V4.1 Utility Pro (Fal) | pictures from words | $0.21 |  |
| `fal/recraft-v4.1-flash` | Recraft V4.1 Flash (Fal) | pictures from words | $0.007 |  |
| `fal/recraft-v4.1-flash-v2` | Recraft V4.1 Flash V2 (Fal) | pictures from words | $0.007 |  |
| `fal/recraft-v4-style` | Recraft V4 Style (Fal) | pictures from words | $0.035 |  |
| `fal/recraft-v4-style-pro` | Recraft V4 Pro Style (Fal) | pictures from words | $0.10 |  |
| `fal/recraft-v4-style-vector` | Recraft V4 Style Vector (Fal) | pictures from words | $0.05 |  |
| `fal/recraft-v4-style-pro-vector` | Recraft V4 Pro Style Vector (Fal) | pictures from words | $0.12 |  |
| `fal/recraft-vectorize` | Recraft Vectorize (Fal) | changes a picture | $0.01 |  |
| `fal/recraft-vectorize-pro` | Recraft Vectorize Pro (Fal) | changes a picture | $0.04 |  |
| `fal/recraft-upscale-crisp` | Recraft Crisp Upscale (Fal) | changes a picture | $0.004 |  |
| `fal/recraft-upscale-creative` | Recraft Creative Upscale (Fal) | changes a picture | $0.25 |  |
| `fal/bria-fibo-2` | Bria FIBO 2 (Fal) | pictures from words | $0.04 |  |
| `fal/bria-fibo-2-edit` | Bria FIBO 2 Edit (Fal) | changes a picture | $0.04 |  |
| `fal/bria-fibo-gen-1.5` | Bria FIBO Gen 1.5 (Fal) | pictures from words | $0.04 |  |
| `fal/bria-fibo-edit-1.5` | Bria FIBO Edit 1.5 (Fal) | changes a picture | $0.04 |  |
| `fal/bria-genfill-v2` | Bria GenFill v2 (Fal) | changes a picture | $0.04 |  |
| `fal/bria-eraser` | Bria Eraser (Fal) | changes a picture | $0.04 |  |
| `fal/bria-expand` | Bria Expand (Fal) | changes a picture | $0.04 |  |
| `fal/bria-replace-background` | Bria Replace Background (Fal) | gives a picture another background | $0.04 |  |
| `fal/bria-increase-resolution` | Bria Increase Resolution (Fal) | changes a picture | $0.04 |  |
| `fal/bria-upscale-exact` | Bria Upscale Exact (Fal) | changes a picture | $0.08 |  |
| `fal/bria-guided-remove-background` | Bria Guided Remove Background (Fal) | changes a picture | $0.03 |  |
| `fal/bria-extract-object` | Bria Extract Object (Fal) | changes a picture | $0.02 |  |
| `fal/bria-virtual-try-on` | Bria Virtual Try-On (Fal) | changes a picture | $0.04 |  |
| `fal/bria-product-holding` | Bria Product Holding (Fal) | changes a picture | $0.04 |  |
| `fal/nano-banana-3` | Nano Banana 3 (fal) | pictures from words or pictures | $0.0414 |  |
| `fal/nano-banana-2.1` | Nano Banana 2.1 (fal) | pictures from words or pictures | $0.0414 |  |
| `fal/nano-banana-lite` | Nano Banana Lite (fal) | pictures from words or pictures | $0.0421 |  |
| `fal/nano-banana-2` | Nano Banana 2 (fal) | pictures from words or pictures | $0.08 |  |
| `fal/nano-banana-pro` | Nano Banana Pro (fal) | pictures from words or pictures | $0.15 |  |
| `fal/gpt-image-2.6-sunburst` | GPT Image 2.6 Sunburst (fal) | pictures from words or pictures | $0.0363 |  |
| `fal/gpt-image-2.6-flare` | GPT Image 2.6 Flare (fal) | pictures from words or pictures | $0.0363 |  |
| `fal/gpt-image-2.5-sunburst` | GPT Image 2.5 Sunburst (fal) | pictures from words or pictures | $0.0363 |  |
| `fal/gpt-image-2.5-flare` | GPT Image 2.5 Flare (fal) | pictures from words or pictures | $0.0363 |  |
| `fal/gpt-image-2` | GPT Image 2 (fal) | pictures from words or pictures | $0.1451 |  |
| `fal/seedream-5.5` | Seedream 5.5 (fal) | pictures from words or pictures | $0.0525 |  |
| `fal/seedream-5-pro` | Seedream 5.0 Pro (fal) | pictures from words or pictures | $0.135 |  |
| `fal/seedream-5-flash` | Seedream 5.0 Flash (fal) | pictures from words or pictures | $0.027 |  |
| `fal/seedream-5-lite` | Seedream 5.0 Lite (fal) | pictures from words or pictures | $0.035 |  |
| `fal/seedream-4.5` | Seedream 4.5 (fal) | pictures from words or pictures | $0.04 |  |
| `fal/ideogram-4.6` | Ideogram 4.6 (fal) | pictures from words or pictures | $0.06 |  |
| `fal/ideogram-4.5` | Ideogram 4.5 (fal) | pictures from words or pictures | $0.06 |  |
| `fal/muse-image-2` | Muse Image 2 (fal) | pictures from words or pictures | $0.01 |  |
| `fal/grok-imagine-image-2.0` | Grok Imagine Image 2.0 (fal) | pictures from words or pictures | $0.06 |  |
| `fal/grok-imagine-image-quality` | Grok Imagine Image Quality (fal) | pictures from words or pictures | $0.05 |  |
| `fal/qwen-image-3` | Qwen-Image 3 (fal) | pictures from words or pictures | $0.04 |  |
| `fal/wan-2.7-image` | Wan 2.7 Image (fal) | pictures from words or pictures | $0.03 |  |
| `fal/wan-2.7-image-pro` | Wan 2.7 Image Pro (fal) | pictures from words or pictures | $0.075 |  |
| `fal/kling-image-v4` | Kling Image 4.0 (fal) | pictures from words or pictures | $0.063 |  |
| `fal/kling-image-v3` | Kling Image 3.0 (fal) | pictures from words or pictures | $0.028 |  |
| `fal/kling-image-o3` | Kling Image O3 (fal) | pictures from words or pictures | $0.028 |  |
| `fal/mai-image-2.7` | MAI-Image-2.7 (fal) | pictures from words or pictures | $0.0354 |  |
| `fal/mai-image-2.7-flash` | MAI-Image-2.7 Flash (fal) | pictures from words or pictures | $0.0105 |  |
| `fal/minimax-h3-image` | MiniMax H3 Image (fal) | pictures from words or pictures | $0.02333 |  |
| `fal/minimax-h3-image-highspeed` | MiniMax H3 Image Highspeed (fal) | pictures from words or pictures | $0.03622 |  |
| `fal/krea-3` | Krea 3 (fal) | pictures from words or pictures | $0.06 |  |
| `fal/krea-2-large` | Krea 2 Large (fal) | pictures from words or pictures | $0.06 |  |
| `fal/krea-2-medium` | Krea 2 Medium (fal) | pictures from words or pictures | $0.03 |  |
| `fal/krea-2-medium-turbo` | Krea 2 Medium Turbo (fal) | pictures from words or pictures | $0.015 |  |
| `fal/luma-uni-1` | Luma Uni-1 (fal) | pictures from words or pictures | $0.042 |  |
| `fal/luma-uni-1-max` | Luma Uni-1 Max (fal) | pictures from words or pictures | $0.102 |  |
| `fal/hunyuan-image-3` | Hunyuan Image 3 Instruct (fal) | pictures from words or pictures | $0.09 |  |
| `fal/vidu-q2-image` | Vidu Q2 Image (fal) | pictures from words or pictures | $0.10 |  |
| `fal/qwen-image-2512` | Qwen-Image 2512 (fal) | pictures from words | $0.02 |  |
| `fal/qwen-image-edit-2511` | Qwen-Image Edit 2511 (fal) | changes a picture | $0.03 |  |
| `fal/z-image-turbo` | Z-Image Turbo (fal) | pictures from words or pictures | $0.005 |  |
| `fal/hidream-o1-image` | HiDream-O1-Image (fal) | pictures from words or pictures | $0.01 |  |
| `fal/hidream-o1-image-dev` | HiDream-O1-Image Dev (fal) | pictures from words or pictures | $0.005 |  |
| `fal/ernie-image` | ERNIE-Image (fal) | pictures from words | $0.03 |  |
| `fal/ernie-image-turbo` | ERNIE-Image Turbo (fal) | pictures from words | $0.01 |  |
| `fal/kling-image-v4-long` | Kling Image 4.0 Long (fal) | pictures from words or pictures | $0.549 |  |
| `fal/ideogram-vector` | Ideogram Vector (fal) | pictures from words or pictures | $0.16 |  |
| `fal/ideogram-vectorize` | Ideogram Vectorize (fal) | changes a picture | $0.10 |  |
| `fal/krea-2-turbo` | Krea 2 Turbo (fal) | pictures from words or pictures | $0.008 |  |
| `fal/z-image-base` | Z-Image Base (fal) | pictures from words | $0.01 |  |
| `fal/nano-banana-3-upscale` | Nano Banana 3 Upscale (fal) | changes a picture | $0.0613 |  |
| `fal/topaz-upscale-precision` | Topaz Precision Upscale (fal) | changes a picture | $0.08 |  |
| `fal/topaz-upscale-generative` | Topaz Generative Upscale (fal) | changes a picture | $0.08 |  |
| `fal/topaz-upscale-creative` | Topaz Creative Upscale (fal) | changes a picture | $0.16 |  |
| `fal/topaz-upscale-transparent` | Topaz Transparent Upscale (fal) | changes a picture | $0.08 |  |
| `fal/ideogram-object-removal` | Ideogram Object Removal (fal) | changes a picture | $0.03 |  |
| `fal/ideogram-remove-background` | Ideogram Remove Background (fal) | takes a picture's background away | $0.01 |  |
| `fal/ideogram-replace-background` | Ideogram Replace Background (fal) | gives a picture another background | $0.06 |  |
| `fal/pixelcut-remove-background` | Pixelcut Background Removal (fal) | takes a picture's background away | $0.016 |  |
| `fal/pixelcut-expand` | Pixelcut Expand (fal) | changes a picture | $0.02 |  |
| `fal/google-virtual-try-on` | Google Virtual Try-On (fal) | changes a picture | $0.075 |  |
| `fal/bria-rmbg-2` | Bria RMBG 2.0 (Fal) | takes a picture's background away | $0.018 |  |
| `fal/birefnet-v2` | BiRefNet v2 (Fal) | takes a picture's background away | $0.00 |  |
| `fal/bria-rmbg-3` | Bria RMBG 3.0 (Fal) | takes a picture's background away | $0.018 |  |
| `fal/recraft-remove-background` | Recraft Remove Background (Fal) | takes a picture's background away | $0.01 |  |
| `fal/sam-3` | SAM 3 (Fal) | selects things in a picture | $0.005 |  |
| `fal/sam-3.1` | SAM 3.1 (Fal) | selects things in a picture | $0.01 |  |
| `fal/nano-banana-3-segment` | Nano Banana 3 Segment (fal) | selects things in a picture | $0.0632 |  |
| `fal/flux-3.1-image` | FLUX 3.1 Image (fal) | pictures from words or pictures | $0.03 |  |
| `fal/flux-3.1-image-fast` | FLUX 3.1 Image Fast (fal) | pictures from words or pictures | $0.015 |  |
| `fal/flux-3-image` | FLUX 3 Image (fal) | pictures from words or pictures | $0.048 |  |
| `fal/flux-3-image-klein` | FLUX 3 Image Klein (fal) | pictures from words or pictures | $0.009 |  |
| `fal/flux-3-image-klein-base` | FLUX 3 Image Klein Base (fal) | pictures from words or pictures | $0.035 |  |
| `fal/video` | Fal Video (generic) | video from words or pictures | $0.02 |  |
| `fal/ltx-2.3` | LTX-2.3 (Fal) | video from words or pictures | $0.48 for 6 s |  |
| `fal/ltx-2.5-pro` | LTX-2.5 Pro (Fal) | video from words or pictures | $1.02 for 6 s |  |
| `fal/ltx-2.5-fast` | LTX-2.5 Fast (Fal) | video from words or pictures | $0.78 for 6 s |  |
| `fal/flux-3-video` | FLUX 3 Video (fal) | video from words or pictures | $0.85 for 5 s |  |
| `fal/flux-3-video-draft` | FLUX 3 Video Draft (fal) | video from words or pictures | $0.30 for 5 s |  |
| `fal/flux-3-max-video` | FLUX 3 Max Video (fal) | video from words or pictures | $0.85 for 5 s |  |
| `fal/flux-3.1-video` | FLUX 3.1 Video (fal) | video from words or pictures | $0.60 for 5 s |  |
| `fal/flux-3.1-video-fast` | FLUX 3.1 Video Fast (fal) | video from words or pictures | $0.50 for 5 s |  |
| `fal/seedance-2.6` | Seedance 2.6 (fal) | video from words or pictures | $2.5435 for 5 s |  |
| `fal/seedance-2.6-flash` | Seedance 2.6 Flash (fal) | video from words or pictures | $1.022 for 5 s |  |
| `fal/seedance-2.5` | Seedance 2.5 (fal) | video from words or pictures | $2.365 for 5 s |  |
| `fal/seedance-2.5-flash` | Seedance 2.5 Flash (fal) | video from words or pictures | $1.522 for 5 s |  |
| `fal/seedance-2.0` | Seedance 2.0 (fal) | video from words or pictures | $1.522 for 5 s |  |
| `fal/seedance-2.0-fast` | Seedance 2.0 Fast (fal) | video from words or pictures | $1.2175 for 5 s |  |
| `fal/seedance-2.0-mini` | Seedance 2.0 Mini (fal) | video from words or pictures | $0.7735 for 5 s |  |
| `fal/kling-video-v4.5-preview` | Kling 4.5 Preview (fal) | video from words or pictures | $2.46 for 10 s |  |
| `fal/kling-video-v4` | Kling 4.0 (fal) | video from words or pictures | $1.175 for 5 s |  |
| `fal/kling-video-v4-flash` | Kling 4.0 Flash (fal) | video from words or pictures | $0.47 for 5 s |  |
| `fal/kling-video-v3-standard` | Kling 3.0 Standard (fal) | video from words or pictures | $0.63 for 5 s |  |
| `fal/kling-video-v3-pro` | Kling 3.0 Pro (fal) | video from words or pictures | $0.84 for 5 s |  |
| `fal/kling-video-v3-4k` | Kling 3.0 4K (fal) | video from words or pictures | $2.10 for 5 s |  |
| `fal/kling-video-v3-turbo-standard` | Kling 3.0 Turbo Standard (fal) | video from words or pictures | $0.56 for 5 s |  |
| `fal/kling-video-v3-turbo-pro` | Kling 3.0 Turbo Pro (fal) | video from words or pictures | $0.70 for 5 s |  |
| `fal/kling-video-o3-standard` | Kling O3 Standard (fal) | video from words or pictures | $0.42 for 5 s |  |
| `fal/kling-video-o3-pro` | Kling O3 Pro (fal) | video from words or pictures | $0.56 for 5 s |  |
| `fal/kling-video-o3-4k` | Kling O3 4K (fal) | video from words or pictures | $2.10 for 5 s |  |
| `fal/veo-3.1` | Veo 3.1 (fal) | video from words or pictures | $3.20 for 8 s |  |
| `fal/veo-3.1-fast` | Veo 3.1 Fast (fal) | video from words or pictures | $1.20 for 8 s |  |
| `fal/veo-3.1-lite` | Veo 3.1 Lite (fal) | video from words or pictures | $0.40 for 8 s |  |
| `fal/gemini-omni-flash-1.2` | Gemini Omni Flash 1.2 (fal) | video from words or pictures | $0.6552 for 8 s |  |
| `fal/gemini-omni-flash-1.1` | Gemini Omni Flash 1.1 (fal) | video from words or pictures | $0.80 for 8 s |  |
| `fal/happy-wan` | HappyWan (fal) | video from words or pictures | $1.00 for 5 s |  |
| `fal/happy-wan-prime` | HappyWan Prime (fal) | video from words or pictures | $1.40 for 5 s |  |
| `fal/wan-3.0` | Wan 3.0 (fal) | video from words or pictures | $1.00 for 5 s |  |
| `fal/wan-3.0-prime` | Wan 3.0 Prime (fal) | video from words or pictures | $1.40 for 5 s |  |
| `fal/happy-horse-1.1` | Happy Horse 1.1 (fal) | video from words or pictures | $0.90 for 5 s |  |
| `fal/wan-2.7-video` | Wan 2.7 (fal) | video from words or pictures | $0.75 for 5 s |  |
| `fal/minimax-h3` | MiniMax H3 (fal) | video from words or pictures | $0.65 for 5 s |  |
| `fal/minimax-h3-max` | MiniMax H3 Max (fal) | video from words or pictures | $0.40 for 5 s |  |
| `fal/minimax-h3-max-turbo` | MiniMax H3 Max Turbo (fal) | video from words or pictures | $0.20 for 5 s |  |
| `fal/hailuo-2.3-standard` | Hailuo 2.3 Standard (fal) | video from words or pictures | $0.28 for 6 s |  |
| `fal/hailuo-2.3-pro` | Hailuo 2.3 Pro (fal) | video from words or pictures | $0.49 |  |
| `fal/hailuo-2.3-fast-standard` | Hailuo 2.3 Fast Standard (fal) | video from pictures | $0.19 for 6 s |  |
| `fal/hailuo-2.3-fast-pro` | Hailuo 2.3 Fast Pro (fal) | video from pictures | $0.33 |  |
| `fal/pixverse-v7` | PixVerse V7 (fal) | video from words or pictures | $0.3552 for 5 s |  |
| `fal/pixverse-v6` | PixVerse V6 (fal) | video from words or pictures | $0.225 for 5 s |  |
| `fal/pixverse-v6-max` | PixVerse V6 Max (fal) | video from words or pictures | $0.495 for 5 s |  |
| `fal/pixverse-c1` | PixVerse C1 (fal) | video from words or pictures | $0.25 for 5 s |  |
| `fal/vidu-q4` | Vidu Q4 (fal) | video from pictures | $0.475 for 5 s |  |
| `fal/vidu-q3` | Vidu Q3 (fal) | video from words or pictures | $0.77 for 5 s |  |
| `fal/vidu-q3-turbo` | Vidu Q3 Turbo (fal) | video from words or pictures | $0.385 for 5 s |  |
| `fal/vidu-q3-mix` | Vidu Q3 Mix (fal) | video from pictures | $0.77 for 5 s |  |
| `fal/grok-imagine-video-1.5` | Grok Imagine Video 1.5 (fal) | video from words or pictures | $0.84 for 6 s |  |
| `fal/grok-imagine-video-1.5-lite` | Grok Imagine Video 1.5 Lite (fal) | video from words or pictures | $0.18 for 6 s |  |
| `fal/grok-imagine-video` | Grok Imagine Video 1.0 (fal) | video from words or pictures | $0.42 for 6 s |  |
| `fal/muse-video-2` | Muse Video 2 (fal) | video from words or pictures | $0.40 for 5 s |  |
| `fal/luma-ray-3.2` | Luma Ray 3.2 (fal) | video from words or pictures | $0.15 for 5 s |  |
| `fal/magi-2` | Magi 2 (fal) | video from words or pictures | $0.50 for 5 s |  |
| `fal/kandinsky-6-pro` | Kandinsky 6.0 Pro (fal) | video from words or pictures | $1.35 |  |
| `fal/heygen-video` | HeyGen Video (fal) | video from words or pictures | $0.175 for 5 s |  |
| `fal/mischief-2` | Mischief 2 (fal) | video from words or pictures | $0.10 for 5 s |  |
| `fal/ltx-2.3-quality` | LTX-2.3 Quality (fal) | video from words or pictures | $0.2738 for 5 s |  |
| `fal/flux-3-extend-video` | FLUX 3 Extend Video (fal) | makes a clip longer | $2.05 for 5 s |  |
| `fal/flux-3-extend-video-draft` | FLUX 3 Extend Video Draft (fal) | makes a clip longer | $0.60 for 5 s |  |
| `fal/veo-3.1-extend-video` | Veo 3.1 Extend Video (fal) | makes a clip longer | $2.80 for 7 s |  |
| `fal/veo-3.1-fast-extend-video` | Veo 3.1 Fast Extend Video (fal) | makes a clip longer | $1.05 for 7 s |  |
| `fal/gemini-omni-flash-1.2-extend-video` | Gemini Omni Flash 1.2 Extend Video (fal) | makes a clip longer | $0.6592 for 8 s |  |
| `fal/minimax-h3-max-turbo-extend-video` | MiniMax H3 Max Turbo Extend Video (fal) | makes a clip longer | $0.20 for 5 s |  |
| `fal/pixverse-v6-extend-video` | PixVerse V6 Extend Video (fal) | makes a clip longer | $0.225 for 5 s |  |
| `fal/vidu-q2-extend-video` | Vidu Q2 Pro Extend Video (fal) | makes a clip longer | $0.30 for 4 s |  |
| `fal/luma-ray-3.2-edit-video` | Luma Ray 3.2 Edit Video (fal) | changes a clip | $0.72 for 5 s |  |
| `fal/wan-2.7-edit-video` | Wan 2.7 Edit Video (fal) | changes a clip | $0.75 for 5 s |  |
| `fal/flux-3-edit-video` | FLUX 3 Edit Video (fal) | changes a clip | $0.15 |  |
| `fal/kling-v4-edit-video` | Kling 4.0 Edit Video (fal) | changes a clip | $1.41 |  |
| `fal/kling-v4-flash-edit-video` | Kling 4.0 Flash Edit Video (fal) | changes a clip | $0.63 |  |
| `fal/kling-o3-standard-edit-video` | Kling O3 Standard Edit Video (fal) | changes a clip | $0.63 |  |
| `fal/kling-o3-pro-edit-video` | Kling O3 Pro Edit Video (fal) | changes a clip | $0.84 |  |
| `fal/kling-o3-4k-edit-video` | Kling O3 4K Edit Video (fal) | changes a clip | $2.10 |  |
| `fal/gemini-omni-flash-1.1-edit-video` | Gemini Omni Flash 1.1 Edit Video (fal) | changes a clip | $0.50 |  |
| `fal/gemini-omni-flash-1.2-edit-video` | Gemini Omni Flash 1.2 Edit Video (fal) | changes a clip | $0.4115 |  |
| `fal/happy-wan-edit-video` | HappyWan Edit Video (fal) | changes a clip | $2.00 |  |
| `fal/happy-wan-extend-video` | HappyWan Extend Video (fal) | makes a clip longer | $2.00 for 5 s |  |
| `fal/happy-wan-prime-edit-video` | HappyWan Prime Edit Video (fal) | changes a clip | $2.24 |  |
| `fal/happy-wan-prime-extend-video` | HappyWan Prime Extend Video (fal) | makes a clip longer | $2.24 for 5 s |  |
| `fal/happy-horse-edit-video` | HappyHorse Edit Video (fal) | changes a clip | $2.80 |  |
| `fal/grok-imagine-edit-video` | Grok Imagine Edit Video (fal) | changes a clip | $0.30 |  |
| `fal/grok-imagine-extend-video` | Grok Imagine Extend Video (fal) | makes a clip longer | $0.35 for 6 s |  |
| `fal/muse-video-2-extend-video` | Muse Video 2 Extend Video (fal) | makes a clip longer | $0.80 for 5 s |  |
| `fal/muse-video-2-edit-video` | Muse Video 2 Edit Video (fal) | changes a clip | $0.80 for 5 s |  |
| `fal/luma-ray-3.2-reframe-video` | Luma Ray 3.2 Reframe Video (fal) | changes a clip | $0.30 |  |
| `fal/bria-erase-video` | Bria Erase Video (fal) | changes a clip | $0.70 |  |
| `fal/ltx-2.3-retake-video` | LTX-2.3 Retake Video (fal) | makes a part of a clip anew | $0.50 |  |
| `fal/hyper3d-rodin` | Hyper3D Rodin (Fal) | 3D from words, a picture or several sides | $0.40 |  |
| `fal/trellis` | TRELLIS (Fal) | 3D from a picture | $0.02 |  |
| `fal/hunyuan3d-v2` | Hunyuan3D v2 (Fal) | 3D from a picture | $0.16 |  |
| `fal/tripo-h3.1-multiview` | Tripo H3.1 Multiview to 3D (Fal) | 3D from several sides | $0.30 |  |
| `fal/hunyuan3d-v3.1-pro` | Hunyuan3D 3.1 Pro (Fal) | 3D from a picture or several sides | $0.50 | until 2027-02-08, then `fal/hunyuan3d-v3.6` |
| `fal/hunyuan3d-v3.6` | Hunyuan3D 3.6 (Fal) | 3D from words, a picture or several sides | $1.40 |  |
| `fal/meshy-v7.5` | Meshy 7.5 (Fal) | 3D from words, a picture or several sides | $1.20 |  |
| `fal/meshy-v7.1` | Meshy 7.1 (Fal) | 3D from words, a picture or several sides | $1.20 |  |
| `fal/meshy-t3-preview` | Meshy T3 Preview (Fal) | 3D from words or a picture | $0.80 |  |
| `fal/meshy-t2.5` | Meshy T2.5 (Fal) | 3D from words or a picture | $0.60 |  |
| `fal/meshy-t2` | Meshy T2 (Fal) | 3D from words or a picture | $0.60 |  |
| `fal/tripo-h3.5` | Tripo H3.5 (Fal) | 3D from words, a picture or several sides | $0.40 |  |
| `fal/tripo-p2` | Tripo P2 (Fal) | 3D from words or a picture | $1.10 |  |
| `fal/tripo-h3.1` | Tripo H3.1 (Fal) | 3D from words or a picture | $0.20 |  |
| `fal/tripo-p1` | Tripo P1 (Fal) | 3D from a picture | $0.50 |  |
| `fal/hyper3d-rodin-v2.5` | Hyper3D Rodin Gen-2.5 (Fal) | 3D from words, a picture or several sides | $0.40 |  |
| `fal/hyper3d-rodin-v2.5-fast` | Hyper3D Rodin Gen-2.5 Fast (Fal) | 3D from words, a picture or several sides | $0.10 |  |
| `fal/hyper3d-lowpoly` | Hyper3D Low-Poly (Fal) | 3D from words, a picture or several sides | $0.20 |  |
| `fal/seed3d-v3` | Seed3D 3.0 (Fal) | 3D from a picture or several sides | $0.504 |  |
| `fal/trellis-2` | TRELLIS.2 (Fal) | 3D from a picture | $0.30 |  |
| `fal/hi3d-v3` | Hi3D 3.0 (Fal) | 3D from a picture or several sides | $2.10 |  |
| `fal/idol-max` | Idol Max (Fal) | 3D from a picture | $0.20 |  |
| `fal/idol-max-turbo` | Idol Max Turbo (Fal) | 3D from a picture | $0.10 |  |
| `fal/meshy-rig` | Meshy Auto Rig (Fal) | gives a 3D model a skeleton | $0.20 |  |
| `fal/hyper3d-rig` | Hyper3D Auto Rig (Fal) | gives a 3D model a skeleton | $0.20 |  |
| `fal/meshy-v7-retexture` | Meshy 7 Retexture (Fal) | paints a 3D model anew | $0.30 |  |
| `fal/meshy-n1-retexture` | Meshy N1 Retexture (Fal) | paints a 3D model anew | $0.30 |  |
| `fal/meshy-v6-lite-retexture` | Meshy 6 Lite Retexture (Fal) | paints a 3D model anew | $0.30 |  |
| `fal/seed3d-v3-texture` | Seed3D 3.0 Texture (Fal) | paints a 3D model anew | $0.288 |  |
| `fal/trellis-2-retexture` | TRELLIS.2 Retexture (Fal) | paints a 3D model anew | $0.24 |  |
| `fal/hyper3d-lowpoly-remesh` | Hyper3D Low-Poly Remesh (Fal) | rebuilds a 3D model's surface | $0.20 |  |
| `fal/hi3d-split` | Hi3D Split (Fal) | takes a 3D model apart | $0.40 |  |
| `fal/hi3d-character-split` | Hi3D Character Split (Fal) | takes a 3D model apart | $0.40 |  |

<!-- /models -->
