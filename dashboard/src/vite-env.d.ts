/// <reference types="vite/client" />

// Injected at build time by vite.config.ts `define` — the resolved API base URL
// (VITE_API_URL in prod, http://localhost:4000 fallback in dev). Where litegen
// serves the dashboard itself, the page says so and this isn't used (sdk-client.ts).
declare const __LITEGEN_API_BASE__: string;
