// Test-only reverse proxy for the mixed-running e2e (E2E_BACKEND=rust, see playwright.config.ts):
// the ported routes go to the Rust API, the rest of /api to Nest, everything else (the built
// frontend) to Rust. Usage: node e2e/mixed-proxy.ts <port> <nestPort> <rustPort>
// See openwiki/architecture/rust-api.md.
import http from 'node:http';
import { pathToFileURL } from 'node:url';

type Backend = 'nest' | 'rust';

interface ApiRoute {
  method?: string;
  path: RegExp;
  to: Backend;
}

/**
 * Which server answers an API path (lowercased, without a trailing slash, as Express matches),
 * first match wins; any other /api path goes to Nest. Switching a prefix back is one line.
 * The list mirrors the routers crates/bosco-api/src/app.rs merges.
 */
export const API_ROUTES: readonly ApiRoute[] = [
  // Person erasure stays on Nest while career is: the Rust erasure refuses (503
  // erasure_incomplete) when a Nest-served module is set up, and career is here. Moves to Rust
  // with career's port (lot R5 step 4).
  { method: 'DELETE', path: /^\/api\/people\/[^/]+$/, to: 'nest' },
  { path: /^\/api\/health$/, to: 'rust' },
  { path: /^\/api\/auth\/(login|callback|me|logout|logout-everywhere)$/, to: 'rust' },
  { path: /^\/api\/manager-key$/, to: 'rust' },
  // The list, and each module whose crate is ported (lot R5); the others stay on Nest.
  { path: /^\/api\/modules(\/example-notes(\/.*)?)?$/, to: 'rust' },
  { path: /^\/api\/people(\/import)?$/, to: 'rust' },
  { path: /^\/api\/people\/[^/]+(\/export|\/handover)?$/, to: 'rust' },
  { path: /^\/api\/teams(\/.*)?$/, to: 'rust' },
];

/** `rust` or `nest` for a request line. */
export function pickBackend(method: string | undefined, url: string | undefined): Backend {
  const pathname = new URL(url ?? '/', 'http://proxy').pathname.toLowerCase();
  const path = pathname.length > 1 ? pathname.replace(/\/$/, '') : pathname;
  if (!/^\/api(\/|$)/.test(path)) return 'rust';
  const route = API_ROUTES.find(
    (candidate) =>
      (candidate.method === undefined || candidate.method === method) && candidate.path.test(path),
  );
  return route?.to ?? 'nest';
}

// Node sets its own framing and connection headers on the proxied response.
const HOP_BY_HOP = new Set(['connection', 'keep-alive', 'transfer-encoding']);

function withoutHopByHop(rawHeaders: readonly string[]): string[] {
  const kept: string[] = [];
  for (let index = 0; index + 1 < rawHeaders.length; index += 2) {
    const name = rawHeaders[index] ?? '';
    if (!HOP_BY_HOP.has(name.toLowerCase())) {
      kept.push(name, rawHeaders[index + 1] ?? '');
    }
  }
  return kept;
}

/**
 * Starts the proxy on loopback only; the Host header is forwarded as is, so both servers see the
 * public origin.
 */
export function startProxy(options: { port: number; ports: Record<Backend, number> }): http.Server {
  const { port, ports } = options;
  const server = http.createServer((request, response) => {
    const upstream = http.request(
      {
        host: '127.0.0.1',
        port: ports[pickBackend(request.method, request.url)],
        method: request.method,
        path: request.url,
        headers: request.headers,
      },
      (answer) => {
        response.writeHead(
          answer.statusCode ?? 502,
          answer.statusMessage,
          withoutHopByHop(answer.rawHeaders),
        );
        answer.on('error', (error) => response.destroy(error));
        answer.pipe(response);
      },
    );
    upstream.on('error', (error) => {
      console.error(`mixed-proxy: ${request.method} ${request.url}: ${error.message}`);
      if (response.headersSent) {
        response.destroy(error);
      } else {
        response.writeHead(502, { 'content-type': 'text/plain' }).end('Bad gateway');
      }
    });
    // A client that goes away mid-request does not leave the upstream request open.
    response.on('close', () => upstream.destroy());
    request.pipe(upstream);
  });
  server.listen(port, '127.0.0.1');
  return server;
}

if (process.argv[1] !== undefined && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [port, nest, rust] = process.argv.slice(2);
  startProxy({ port: Number(port), ports: { nest: Number(nest), rust: Number(rust) } });
}
