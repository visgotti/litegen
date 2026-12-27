/** WebCrypto, which Node 18 keeps in a module of its own. */
async function subtleCrypto(): Promise<SubtleCrypto> {
  if (globalThis.crypto?.subtle) return globalThis.crypto.subtle;
  const node = "node:crypto"; // a name in a variable, so that no bundler looks for it
  return ((await import(/* @vite-ignore */ /* webpackIgnore: true */ node)) as { webcrypto: { subtle: SubtleCrypto } }).webcrypto.subtle;
}

const hex = (bytes: ArrayBuffer): string => Array.from(new Uint8Array(bytes), (b) => b.toString(16).padStart(2, "0")).join("");

/** True for bytes from any realm: a test runner or an edge runtime may hand out its own `ArrayBuffer`. */
function isBytes(v: unknown): v is ArrayBuffer | ArrayBufferView {
  return ArrayBuffer.isView(v) || Object.prototype.toString.call(v) === "[object ArrayBuffer]";
}

/**
 * Whether a webhook was signed for this API key: `body` is the request's raw
 * body, `signature` its `X-Litegen-Signature` header and `apiKey` the key whose
 * `webhook_url` it was sent to.
 *
 * ```ts
 * app.post("/litegen-webhook", express.raw({ type: "*\/*" }), async (req, res, next) => {
 *   try {
 *     if (!(await verifyWebhook(req.body, req.header("X-Litegen-Signature"), process.env.LITEGEN_API_KEY!))) {
 *       return res.sendStatus(401);
 *     }
 *     const generation = JSON.parse(req.body.toString());
 *     res.sendStatus(204);
 *   } catch (err) {
 *     next(err); // Express 4 doesn't catch an async handler's error, and Node would end the process.
 *   }
 * });
 * ```
 *
 * Pass the body as it arrived, before anything parses it: JSON written again is
 * other bytes. Anything but text or bytes, such as the object a JSON parser
 * leaves, is `false`, and so is every webhook when `apiKey` is empty. After a
 * `keys.rotate` webhooks are signed with the new key.
 *
 * The header is `sha256=` and the HMAC-SHA256 of the body in hex, keyed with
 * the SHA-256 of the API key in hex. The comparison takes the same time
 * whatever the header holds.
 */
export async function verifyWebhook(
  body: string | ArrayBuffer | ArrayBufferView,
  signature: string | null | undefined,
  apiKey: string,
): Promise<boolean> {
  const utf8 = new TextEncoder();
  const raw = typeof body === "string" ? utf8.encode(body) : body;
  const given = /^sha256=([0-9a-f]{64})$/i.exec(signature ?? "")?.[1];
  // Anybody can sign for an empty key.
  if (!given || !apiKey || !isBytes(raw)) return false;
  const subtle = await subtleCrypto();
  const secret = hex(await subtle.digest("SHA-256", utf8.encode(apiKey)));
  const key = await subtle.importKey("raw", utf8.encode(secret), { name: "HMAC", hash: "SHA-256" }, false, ["verify"]);
  const expected = Uint8Array.from(given.match(/../g) as string[], (pair) => Number.parseInt(pair, 16));
  // A view, since Node before 22 takes no other realm's ArrayBuffer here. The cast is for TS >= 5.7, whose BufferSource only admits views
  // over a plain ArrayBuffer.
  return subtle.verify("HMAC", key, expected, (ArrayBuffer.isView(raw) ? raw : new Uint8Array(raw)) as BufferSource);
}
