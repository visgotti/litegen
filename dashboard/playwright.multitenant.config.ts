import { defineConfig } from '@playwright/test';
import path from 'path';
import { fileURLToPath } from 'url';
import { recording } from './e2e/recording';
import { BINARY_PATH, SERVER_ENV, keptIn } from './e2e/server';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

const BACKEND_CWD = path.resolve(__dirname, '../litegen-core'); // so embedded ./migrations/sqlite resolves
const DB_PATH = '/tmp/litegen-e2e-mt.db';

export default defineConfig({
  testDir: './e2e-mt',
  // A test.only left in a spec fails CI instead of hiding the rest.
  forbidOnly: !!process.env.CI,
  // A machine that is building something else at the same time answers slowly.
  expect: { timeout: 10_000 },
  timeout: 240_000,
  reporter: [['list'], ['html', { open: 'never' }]],
  use: {
    baseURL: 'http://127.0.0.1:5274/',
    ...recording(true),
  },
  webServer: [
    {
      // Recreate a fresh DB each run, then run the litegen binary in HOSTED mode.
      // `exec` so the binary inherits the PID (Playwright can SIGTERM it cleanly).
      command: `rm -f ${DB_PATH} && exec ${BINARY_PATH}`,
      cwd: BACKEND_CWD,
      // /health/live is unauthenticated and always returns 200 (bare /health requires
      // Scope::Read and returns 401, which is a flaky readiness signal).
      url: 'http://127.0.0.1:5199/health/live',
      reuseExistingServer: false,
      timeout: 60_000,
      env: {
        ...SERVER_ENV,
        ...keptIn('test-results'),
        LITEGEN__SERVER__PORT: '5199',
        // As in production, the public URL is the dashboard's origin + /api
        // (vite proxies /api like Caddy does): the MCP OAuth issuer, and the
        // origin of the consent page /oauth/consent.
        LITEGEN__SERVER__PUBLIC_BASE_URL: 'http://127.0.0.1:5274/api',
        LITEGEN__DATABASE_URL: `sqlite://${DB_PATH}?mode=rwc`,
        LITEGEN__MODE: 'hosted',
        LITEGEN__MASTER_KEY: 'mt-master-key',
        LITEGEN__SECRETS_KEY: 'MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=', // 32 bytes base64
        // The one file operator.spec.ts may import provider keys from.
        LITEGEN__PROVIDER_KEY_FILES: path.resolve(__dirname, 'e2e-mt/fixtures/provider-keys.yaml'),
        LITEGEN_CORS_ORIGINS: 'http://localhost:5274,http://127.0.0.1:5274',
      },
    },
    {
      // Vite dev server on 5274. VITE_PROXY_TARGET makes vite.config.ts proxy /v1,
      // /health, etc. to the backend so session cookies are same-origin (SameSite=Lax).
      // VITE_API_URL points the SDK at the dashboard origin → uses the proxy path.
      command: 'npm run dev -- --port 5274 --host 0.0.0.0',
      url: 'http://127.0.0.1:5274/',
      reuseExistingServer: false,
      timeout: 60_000,
      env: {
        VITE_PROXY_TARGET: 'http://127.0.0.1:5199',
        VITE_API_URL: 'http://127.0.0.1:5274',
      },
    },
  ],
});
