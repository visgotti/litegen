import type { Meta, StoryObj } from '@storybook/react-vite';
import GenerationThumb from './GenerationThumb';
import { CUBE_MESH, IMAGE_URL, TEXTURE, generation } from '../story-fixtures';

/** The small picture in a row of the Generations page, for each kind of result. */
const meta = {
  title: 'Observability/GenerationThumb',
  component: GenerationThumb,
} satisfies Meta<typeof GenerationThumb>;
export default meta;
type Story = StoryObj<typeof meta>;

export const Image: Story = {
  args: { g: generation({ id: 'gen_story_image_0001', model: 'mock/image-gen', media_type: 'image', result_url: IMAGE_URL, metadata: null }) },
};

/** Videos never get a thumbnail frame: a glyph stands in. */
export const Video: Story = {
  args: { g: generation({ id: 'gen_story_video_0001', model: 'mock/video-gen', media_type: 'video', result_url: IMAGE_URL, metadata: null }) },
};

/** The provider's preview render is the 3D thumbnail. */
export const Mesh: Story = { args: { g: generation() } };

/** No preview render: a glyph, not a GL canvas per table row. */
export const MeshWithoutPreview: Story = { args: { g: generation({ id: 'gen_story_3d_0002', metadata: { assets: [CUBE_MESH, TEXTURE] } }) } };

/** A row still in flight has no media yet. */
export const InFlight: Story = { args: { g: generation({ status: 'processing', progress: 66, result_url: null, metadata: null }) } };

/** Its files were deleted: said, and not asked for. */
export const FilesDeleted: Story = { args: { g: { ...generation(), files_deleted_at: '2026-12-01T10:00:00Z', files_deleted_reason: 'deleted' } } };
