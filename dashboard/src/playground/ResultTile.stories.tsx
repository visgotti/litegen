import type { Meta, StoryObj } from '@storybook/react-vite';
import { fn } from 'storybook/test';
import ResultTile from './ResultTile';
import type { ResultTileState } from './types';
import { CUBE_MESH, FULL_ASSETS, IMAGE_URL } from '../story-fixtures';

/** A tile of the Compare grid, in every state it can be in: most of them are transient in the live Playground. */
const base: ResultTileState = {
  key: 'mock/image-gen#0',
  modelId: 'mock/image-gen',
  index: 0,
  status: 'done',
  mediaType: 'image',
  request: { model: 'mock/image-gen', prompt: 'a low-poly fox' },
};
const mesh: ResultTileState = { ...base, key: 'mock/mesh-3d#0', modelId: 'mock/mesh-3d', status: 'queued', mediaType: 'model3d', request: { model: 'mock/mesh-3d', prompt: 'a low-poly fox' } };
const clip: ResultTileState = { ...base, key: 'mock/visual-video-gen#0', modelId: 'mock/visual-video-gen', mediaType: 'video', request: { model: 'mock/visual-video-gen', prompt: 'a low-poly fox' } };

const meta = {
  title: 'Playground/ResultTile',
  component: ResultTile,
  args: { tile: base, onRerun: fn(), onOpen: fn() },
  // The width of one cell in the Compare grid.
  decorators: [Story => <div className="pg-grid" style={{ maxWidth: 300 }}><Story /></div>],
} satisfies Meta<typeof ResultTile>;
export default meta;
type Story = StoryObj<typeof meta>;

/** One of several copies: the seed tells it from the others. */
export const Image: Story = {
  args: { tile: { ...base, url: IMAGE_URL, latencyMs: 900, costUsd: 0.01, request: { ...base.request, seed: 7 } } },
};

/** An image answers at once: nobody polls it. */
export const Generating: Story = { args: { tile: { ...base, status: 'running' } } };

export const Failed: Story = {
  args: { tile: { ...base, status: 'error', error: 'content policy violation' } },
};

/** A clip that is an animated GIF, as the test models make them. */
export const Clip: Story = {
  args: { tile: { ...clip, url: IMAGE_URL, latencyMs: 42_000, costUsd: 1.23 } },
};

export const Queued3D: Story = { args: { tile: mesh } };

/** Submitting the job (the request is in flight, no job id yet). */
export const Submitting3D: Story = { args: { tile: { ...mesh, status: 'running' } } };

/** Accepted, and its job is asked about until it ends. */
export const Polling3D: Story = { args: { tile: { ...mesh, status: 'polling', progress: 66 } } };

/** Completed: the compact viewer with the preview render as its poster. */
export const Mesh: Story = {
  args: { tile: { ...mesh, status: 'done', progress: 100, latencyMs: 4200, costUsd: 0.04, assets: FULL_ASSETS, url: CUBE_MESH.url } },
};

/** A completed job without a mesh breaks the provider contract: said as the error it is. */
export const DoneWithoutMesh: Story = {
  args: { tile: { ...mesh, status: 'done', assets: [], latencyMs: 4200, costUsd: 0 } },
};

/** The user hit Cancel mid-poll: the fan-out sweeps the tile to this error. */
export const Cancelled: Story = {
  args: { tile: { ...mesh, status: 'error', error: 'cancelled' } },
};
