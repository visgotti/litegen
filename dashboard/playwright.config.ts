import { defineConfig } from '@playwright/test';
import { recording } from './e2e/recording';
import { BINARY_PATH, SERVER_ENV, keptIn } from './e2e/server';

const MASTER_KEY = process.env.PLAYWRIGHT_MASTER_KEY ?? 'test-master-key-please-rotate';

export default defineConfig({
  testDir: './e2e',
  // A test.only left in a spec fails CI instead of hiding the rest.
  forbidOnly: !!process.env.CI,
  timeout: 240_000,
  reporter: [
    ['list'],
    ['html', { open: 'never' }],
    // LITEGEN_E2E_TIMELINE=<file>: every step's time beside each video, for
    // an annotated cut of the run.
    ...(process.env.LITEGEN_E2E_TIMELINE ? [['./e2e/timeline-reporter.ts'] as [string]] : []),
  ],
  use: {
    baseURL: 'http://127.0.0.1:5174/',
    ...recording(true),
  },
  webServer: [
    {
      // Start the litegen binary (pre-built release binary)
      command: BINARY_PATH,
      url: 'http://127.0.0.1:5099/health',
      reuseExistingServer: false,
      timeout: 30_000,
      env: {
        ...SERVER_ENV,
        ...keptIn('test-results'),
        LITEGEN__SERVER__PORT: '5099',
        LITEGEN__DATABASE_URL: 'sqlite://:memory:',
        LITEGEN__MASTER_KEY: MASTER_KEY,
        LITEGEN_CORS_ORIGINS: 'http://localhost:5174,http://127.0.0.1:5174',
      },
    },
    {
      // Start vite dev server (bind to all interfaces so 127.0.0.1 check works).
      // VITE_PROXY_TARGET causes vite.config.ts to proxy /v1, /health, etc. to the
      // backend, making session cookies same-origin (SameSite=Lax works correctly).
      // VITE_API_URL is set to the same origin as the dashboard so the SDK client
      // uses the proxy path rather than calling the backend directly.
      command: 'npm run dev -- --port 5174 --host 0.0.0.0',
      url: 'http://127.0.0.1:5174/',
      reuseExistingServer: false,
      timeout: 30_000,
      env: {
        VITE_PROXY_TARGET: 'http://127.0.0.1:5099',
        VITE_API_URL: 'http://127.0.0.1:5174',
      },
    },
  ],
});
