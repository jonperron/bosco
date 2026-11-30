import { Logger, type ArgumentsHost } from '@nestjs/common';
import { MasterKeyBusyError, MasterKeyMismatchError } from '@bosco/db';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { MasterKeyStateFilter } from '@/crypto/master-key-state.filter.js';

function hostWithResponse(): ArgumentsHost {
  const response = { status: () => response, set: () => response, json: () => response };
  return { switchToHttp: () => ({ getResponse: () => response }) } as unknown as ArgumentsHost;
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe('MasterKeyStateFilter logging', () => {
  it('logs a busy state at warn level, never error', () => {
    const error = vi.spyOn(Logger.prototype, 'error').mockImplementation(() => undefined);
    const warn = vi.spyOn(Logger.prototype, 'warn').mockImplementation(() => undefined);
    const filter = new MasterKeyStateFilter();
    for (let call = 0; call < 3; call += 1) {
      filter.catch(new MasterKeyBusyError(), hostWithResponse());
    }
    expect(error).not.toHaveBeenCalled();
    expect(warn).toHaveBeenCalled();
  });

  it('logs a rotated master key at error level once, not once per request', () => {
    const error = vi.spyOn(Logger.prototype, 'error').mockImplementation(() => undefined);
    const filter = new MasterKeyStateFilter();
    for (let call = 0; call < 3; call += 1) {
      filter.catch(new MasterKeyMismatchError(), hostWithResponse());
    }
    expect(error).toHaveBeenCalledTimes(1);
  });
});
