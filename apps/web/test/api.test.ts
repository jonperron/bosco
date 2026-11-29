import { describe, expect, it, vi } from 'vitest';

type Middleware = { onResponse: (options: { response: Response }) => unknown };

const mocks = vi.hoisted(() => ({
  use: vi.fn<(middleware: Middleware) => void>(),
  startSilentSignIn: vi.fn(() => true),
}));

vi.mock('@bosco/api-client', () => ({ createApiClient: () => ({ use: mocks.use }) }));
vi.mock('../src/silent-sign-in', () => ({ startSilentSignIn: mocks.startSilentSignIn }));

describe('apiClient', () => {
  it('starts the silent re-sign-in on any 401, and only on a 401', async () => {
    await import('../src/api');
    const middleware = mocks.use.mock.calls[0]?.[0];
    expect(middleware).toBeDefined();

    middleware?.onResponse({ response: new Response(null, { status: 200 }) });
    middleware?.onResponse({ response: new Response(null, { status: 403 }) });
    expect(mocks.startSilentSignIn).not.toHaveBeenCalled();

    middleware?.onResponse({ response: new Response(null, { status: 401 }) });
    expect(mocks.startSilentSignIn).toHaveBeenCalledTimes(1);
  });
});
