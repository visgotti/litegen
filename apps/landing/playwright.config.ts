import { defineConfig } from '@playwright/test';

/** The built site in a browser. Run: `npm run build && npm run test:browser`. */
const PORT = 5188;

export default defineConfig({
  testDir: './e2e',
  testMatch: /\.spec\.ts/,
  // A test.only left in a spec fails CI instead of hiding the rest.
  forbidOnly: !!process.env.CI,
  reporter: [['list']],
  outputDir: 'test-results',
  use: { baseURL: `http://127.0.0.1:${PORT}`, contextOptions: { reducedMotion: 'reduce' }, trace: 'retain-on-failure' },
  webServer: { command: `node e2e/serve.mjs ${PORT}`, url: `http://127.0.0.1:${PORT}/en`, reuseExistingServer: false },
});
