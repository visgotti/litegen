import { defineConfig } from '@playwright/test';
import path from 'path';
import { fileURLToPath } from 'url';
import { recording } from './e2e/recording';
import { BINARY_PATH, SERVER_ENV, keptIn } from './e2e/server';

// Generation call hooks in a real browser (docs/hooks.md): two litegen
// servers, each running one example hook from examples/hooks/, called by a
// customer's app on another origin (e2e-hooks/acme-app.mjs). Run with
//   npx playwright test --config playwright.hooks.config.ts
// It keeps its own output folder and reporter, so it never clears the main
// suite's videos or report.

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

const MASTER_KEY = 'hooks-e2e-master';

const server = (dir: string, port: number) => ({
  command: BINARY_PATH,
  cwd: path.resolve(__dirname, 'e2e-hooks', dir),
  url: `http://127.0.0.1:${port}/health`,
  reuseExistingServer: false,
  timeout: 30_000,
  env: {
    ...SERVER_ENV,
    ...keptIn(`test-results-hooks/${dir}`),
    LITEGEN__SERVER__PORT: String(port),
    LITEGEN__DATABASE_URL: 'sqlite://:memory:',
    LITEGEN__MASTER_KEY: MASTER_KEY,
    // The page calling litegen lives on this origin.
    LITEGEN_CORS_ORIGINS: 'http://127.0.0.1:5299',
    // Read by the example hooks, inherited from litegen's environment.
    ACME_TOKENS: 'alice-token:alice',
    LITEGEN_APP_KEY: MASTER_KEY,
    ALLOWED_ORIGINS: 'http://127.0.0.1:5299',
  },
});

export default defineConfig({
  testDir: './e2e-hooks',
  // A test.only left in a spec fails CI instead of hiding the rest.
  forbidOnly: !!process.env.CI,
  outputDir: './test-results-hooks',
  timeout: 120_000,
  reporter: [['list']],
  use: {
    ...recording(),
  },
  webServer: [
    server('token', 5199),
    server('cookie', 5198),
    // "Acme", the customer's app on another origin (e2e-hooks/acme-app.mjs).
    { command: 'node e2e-hooks/acme-app.mjs', url: 'http://127.0.0.1:5299/', reuseExistingServer: false, timeout: 10_000 },
  ],
});
