import { createServer, type RequestListener } from "node:http";
import type { AddressInfo } from "node:net";
import { onTestFinished } from "vitest";

/** One request as a client sent it. */
export interface Sent {
  method: string;
  /** With its query string, as the client wrote it. */
  path: string;
  headers: Headers;
  body: unknown;
}

export type Scripted = Response | Error | ((sent: Sent, init: RequestInit) => Response | Promise<Response>);

/**
 * A `fetch` that gives each request the next of `answers`, and the last one to
 * all that follow, with every request it was given.
 */
export function scripted(...answers: Scripted[]): { fetch: typeof fetch; sent: Sent[] } {
  const sent: Sent[] = [];
  const fetchImpl = async (input: RequestInfo | URL, init: RequestInit = {}) => {
    const request: Sent = {
      method: init.method ?? "GET",
      path: String(input).replace(/^\w+:\/\/[^/]*/, ""),
      headers: new Headers(init.headers),
      body: typeof init.body === "string" ? JSON.parse(init.body) : init.body,
    };
    const answer = answers[Math.min(sent.push(request), answers.length) - 1]!;
    if (answer instanceof Error) throw answer;
    return typeof answer === "function" ? answer(request, init) : answer.clone();
  };
  return { fetch: fetchImpl as typeof fetch, sent };
}

/** A JSON answer. */
export function json(body: unknown, status = 200, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json", ...headers } });
}

/** A refusal as litegen words one. */
export function refusal(status: number, code: string, headers: Record<string, string> = {}, more: Record<string, unknown> = {}): Response {
  return json({ error: { message: `${code}.`, type: "api_error", code, ...more } }, status, headers);
}

/** What Node's `fetch` throws when a connection fails, by the code and the words of its cause: here, nobody listens at the address. */
export function noAnswer(why = "connect ECONNREFUSED 127.0.0.1:4000", code = "ECONNREFUSED"): TypeError {
  return new TypeError("fetch failed", { cause: Object.assign(new Error(why), { code, syscall: why.split(" ")[0] }) });
}

/** A real server on this machine until the test ends, for what `fetch` itself does. */
export async function serve(listener: RequestListener): Promise<string> {
  const server = createServer(listener);
  onTestFinished(() => {
    server.closeAllConnections();
    server.close();
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  return `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
}
