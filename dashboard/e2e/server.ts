import path from 'path';
import { fileURLToPath } from 'url';

const here = path.dirname(fileURLToPath(import.meta.url));
const at = (variable: string, otherwise: string) => path.resolve(process.env[variable] || path.join(here, otherwise));

/** The litegen server every suite runs: the release build, or the one `LITEGEN_E2E_BINARY` names (`target/debug/litegen`, to iterate). */
export const BINARY_PATH = at('LITEGEN_E2E_BINARY', '../../litegen-core/target/release/litegen');

/** The model catalog it loads: this tree's, or for a build of another day the one `LITEGEN_E2E_MODELS` names. */
export const MODELS_DIR = at('LITEGEN_E2E_MODELS', '../../models');

/**
 * A server shows a vendor's key to the vendor when it is asked whether it works,
 * a made-up one of a test too. What it sends over HTTPS goes to a port here that
 * nobody listens on, so no test reaches a vendor. (A stand-in is on plain HTTP.)
 */
export const NO_VENDOR = { HTTPS_PROXY: 'http://127.0.0.1:9' };

/** Where a suite's server keeps what it makes: among the suite's own `results`, which Playwright clears before each run. */
export const keptIn = (results: string) => ({ LITEGEN_ASSET_DIR: path.join(here, '..', results, 'assets') });

/** What every suite's server is started with, beside its port, its files, its mode and what the suite is about. */
export const SERVER_ENV = {
  ...NO_VENDOR,
  LITEGEN__SERVER__HOST: '127.0.0.1',
  LITEGEN_MODELS_DIR: MODELS_DIR,
  // The mock provider needs no key.
  LITEGEN__PROVIDERS__MOCK__API_KEY: '',
  LITEGEN__CORS__ALLOW_CREDENTIALS: 'true',
  LITEGEN__COOKIE_INSECURE_DEV: 'true',
  // A suite signs up more people a minute than one address may.
  LITEGEN__AUTH__RATE_LIMIT_PER_MINUTE: '0',
};
