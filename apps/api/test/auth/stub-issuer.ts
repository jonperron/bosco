import { createHash, randomUUID } from 'node:crypto';
import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';

import { exportJWK, generateKeyPair, SignJWT, type JWTPayload } from 'jose';

/** What the token endpoint puts in the ID token for one authorization code. */
export interface StubGrant {
  readonly claims: JWTPayload;
  /** Sign with a key the issuer does not publish (forged token). */
  readonly foreignKey?: boolean;
  /** Override the audience (another client's token). */
  readonly audience?: string;
  /** Seconds from now; negative for an expired token. */
  readonly expiresIn?: number;
}

/**
 * A local OpenID provider: discovery, JWKS and token endpoints, enough for the authorization
 * code flow with PKCE. The authorization endpoint is never called: tests read the state, nonce
 * and challenge from the login redirect and register a code with `grant` (`POST /grants` when
 * the stub runs as its own process, for a separately started server).
 */
export interface StubIssuer {
  readonly issuer: string;
  grant(code: string, codeChallenge: string, grant: StubGrant): Promise<void>;
  close(): Promise<void>;
}

export const STUB_CLIENT_ID = 'test-client-id';

/** Starts the stub on 127.0.0.1, on a free port unless `listen` names the host and port. */
export async function startStubIssuer(
  listen: { host: string; port: number } = { host: '127.0.0.1', port: 0 },
): Promise<StubIssuer> {
  const { publicKey, privateKey } = await generateKeyPair('RS256');
  const foreign = await generateKeyPair('RS256');
  // A fresh kid per start: a server that cached an earlier stub's JWKS refetches on a kid miss.
  const kid = randomUUID();
  const jwk = { ...(await exportJWK(publicKey)), kid, alg: 'RS256', use: 'sig' };
  const grants = new Map<string, { challenge: string; grant: StubGrant }>();
  let issuer = '';

  async function token(form: URLSearchParams): Promise<[number, unknown]> {
    const pending = grants.get(form.get('code') ?? '');
    grants.delete(form.get('code') ?? '');
    const verifier = form.get('code_verifier') ?? '';
    const challenge = createHash('sha256').update(verifier).digest('base64url');
    if (pending === undefined || pending.challenge !== challenge) {
      return [400, { error: 'invalid_grant' }];
    }
    const { grant } = pending;
    const now = Math.floor(Date.now() / 1000);
    const idToken = await new SignJWT({ ...grant.claims })
      .setProtectedHeader({ alg: 'RS256', kid })
      .setIssuer(issuer)
      .setAudience(grant.audience ?? STUB_CLIENT_ID)
      .setIssuedAt(now - 5)
      .setExpirationTime(now + (grant.expiresIn ?? 300))
      .sign(grant.foreignKey === true ? foreign.privateKey : privateKey);
    return [200, { access_token: 'stub-access', token_type: 'Bearer', id_token: idToken }];
  }

  function register(body: string): [number, unknown] {
    const { code, codeChallenge, grant } = JSON.parse(body) as {
      code: string;
      codeChallenge: string;
      grant: StubGrant;
    };
    grants.set(code, { challenge: codeChallenge, grant });
    return [204, null];
  }

  const server: Server = createServer((request, response) => {
    const chunks: Buffer[] = [];
    request.on('data', (chunk: Buffer) => chunks.push(chunk));
    request.on('end', () => {
      const reply = ([status, body]: [number, unknown]) => {
        response.writeHead(status, { 'content-type': 'application/json' });
        response.end(body === null ? undefined : JSON.stringify(body));
      };
      const path = new URL(request.url ?? '/', issuer).pathname;
      if (path === '/.well-known/openid-configuration') {
        reply([
          200,
          {
            issuer,
            authorization_endpoint: `${issuer}/authorize`,
            token_endpoint: `${issuer}/token`,
            jwks_uri: `${issuer}/jwks`,
            response_types_supported: ['code'],
            subject_types_supported: ['public'],
            id_token_signing_alg_values_supported: ['RS256'],
            code_challenge_methods_supported: ['S256'],
          },
        ]);
      } else if (path === '/jwks') {
        reply([200, { keys: [jwk] }]);
      } else if (path === '/token' && request.method === 'POST') {
        token(new URLSearchParams(Buffer.concat(chunks).toString())).then(reply, () =>
          reply([500, { error: 'server_error' }]),
        );
      } else if (path === '/grants' && request.method === 'POST') {
        try {
          reply(register(Buffer.concat(chunks).toString()));
        } catch {
          reply([400, { error: 'invalid_request' }]);
        }
      } else {
        reply([404, { error: 'not_found' }]);
      }
    });
  });
  await new Promise<void>((resolve, reject) => {
    server.once('error', reject);
    server.listen(listen.port, listen.host, resolve);
  });
  const host = listen.host.includes(':') ? `[${listen.host}]` : listen.host;
  issuer = `http://${host}:${(server.address() as AddressInfo).port}`;

  return {
    issuer,
    grant: async (code, codeChallenge, grant) => {
      grants.set(code, { challenge: codeChallenge, grant });
    },
    close: () => new Promise<void>((resolve) => server.close(() => resolve())),
  };
}

/** The stub started as its own process (URL mode): grants go over HTTP. */
export function connectStubIssuer(url: string): StubIssuer {
  const issuer = new URL(url).origin;
  return {
    issuer,
    grant: async (code, codeChallenge, grant) => {
      const response = await fetch(`${issuer}/grants`, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ code, codeChallenge, grant }),
      });
      if (response.status !== 204) throw new Error(`stub issuer answered ${response.status}`);
    },
    close: async () => {},
  };
}

// `node test/auth/stub-issuer.ts` (pnpm stub-issuer): listens where BOSCO_TEST_OIDC_ISSUER says,
// until stopped, for a server started with the same value.
if (import.meta.main) {
  const url = new URL(process.env['BOSCO_TEST_OIDC_ISSUER'] ?? 'http://127.0.0.1:4100');
  const host = url.hostname.replace(/^\[(.*)\]$/, '$1');
  // POST /grants mints any identity: never listen beyond the loopback interface.
  if (host !== '127.0.0.1' && host !== '::1') {
    throw new Error(
      'BOSCO_TEST_OIDC_ISSUER must be http://127.0.0.1:<port> or http://[::1]:<port>',
    );
  }
  const stub = await startStubIssuer({ host, port: Number(url.port) });
  console.log(`Stub OIDC issuer listening at ${stub.issuer} (client id ${STUB_CLIENT_ID})`);
  const stop = () => void stub.close().then(() => process.exit(0));
  process.on('SIGINT', stop);
  process.on('SIGTERM', stop);
}
