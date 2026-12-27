/**
 * The static export as a web server gives it: a page at its address without
 * `.html`, and 404.html for what isn't there. The real servers' own rules are
 * deploy/Caddyfile and public/_headers (tested in deploy/test/).
 *
 * node e2e/serve.mjs <port>
 */
import http from 'node:http';
import { existsSync, readFileSync, statSync } from 'node:fs';
import { extname, join, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(fileURLToPath(new URL('..', import.meta.url)), process.env.LANDING_EXPORT_DIR || 'out');
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.svg': 'image/svg+xml', '.png': 'image/png', '.txt': 'text/plain' };

if (!existsSync(join(ROOT, 'en.html'))) throw new Error(`${ROOT} holds no site: run \`npm run build\` first`);
const isFile = (path) => existsSync(path) && statSync(path).isFile();

http
  .createServer((req, res) => {
    const path = join(ROOT, normalize(decodeURIComponent(new URL(req.url, 'http://site').pathname)));
    const found = [path, `${path}.html`].find(isFile);
    const file = found ?? join(ROOT, '404.html');
    res.writeHead(found ? 200 : 404, { 'content-type': TYPES[extname(file)] ?? 'application/octet-stream' });
    res.end(readFileSync(file));
  })
  .listen(Number(process.argv[2]), '127.0.0.1');
