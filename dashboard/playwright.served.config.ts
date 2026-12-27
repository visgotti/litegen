import { defineConfig } from '@playwright/test';
import path from 'path';
import { fileURLToPath } from 'url';
import { recording } from './e2e/recording';
import { BINARY_PATH, MODELS_DIR, NO_VENDOR } from './e2e/server';

// The dashboard as litegen serves it itself, which is what the Docker image does: the built files (`npm run build` first),
// one server, one address, its real headers, and none of the settings the other suites' server has for tests.

const here = path.dirname(fileURLToPath(import.meta.url));

export default defineConfig({
  testDir: './e2e-served',
  // A test.only left in a spec fails CI instead of hiding the rest.
  forbidOnly: !!process.env.CI,
  expect: { timeout: 10_000 },
  timeout: 120_000,
  outputDir: './test-results-served',
  reporter: [['list'], ['html', { open: 'never' }]],
  use: {
    baseURL: 'http://localhost:5299/',
    ...recording(true),
    launchOptions: {
      ...recording(true).launchOptions,
      // Another computer's address, for the tests about plain HTTP over a network.
      args: ['--host-resolver-rules=MAP 10.1.2.3 127.0.0.1'],
    },
  },
  webServer: {
    command: BINARY_PATH,
    url: 'http://127.0.0.1:5299/health/live',
    reuseExistingServer: false,
    timeout: 60_000,
    env: {
      ...NO_VENDOR,
      LITEGEN__SERVER__HOST: '127.0.0.1',
      LITEGEN__SERVER__PORT: '5299',
      LITEGEN__SERVER__PUBLIC_BASE_URL: 'http://localhost:5299',
      LITEGEN__DATABASE_URL: 'sqlite::memory:',
      LITEGEN__MASTER_KEY: 'served-master-key',
      LITEGEN__SECRETS_KEY: 'MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=', // to store vendor keys with
      LITEGEN__PROVIDERS__MOCK__API_KEY: '',
      LITEGEN_ASSET_DIR: path.join(here, 'test-results-served/assets'),
      LITEGEN_MODELS_DIR: MODELS_DIR,
      LITEGEN_DASHBOARD_DIR: path.join(here, 'dist'),
    },
  },
});
