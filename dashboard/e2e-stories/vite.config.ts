import { defineConfig } from 'vite';

// Serves the built Storybook to the stories suite (playwright.stories.config.ts):
// plain files, so a mesh that is missing is a 404 and not the app's first page.
export default defineConfig({
  root: new URL('..', import.meta.url).pathname,
  appType: 'mpa',
  build: { outDir: 'storybook-static' },
  preview: { host: '127.0.0.1', port: 6116, strictPort: true },
});
