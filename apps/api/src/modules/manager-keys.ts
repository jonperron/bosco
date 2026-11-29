import { Global, Injectable, Module, NotImplementedException } from '@nestjs/common';

/** Injection token of the manager-key service the core contract encrypts with. */
export const MANAGER_KEYS = Symbol('MANAGER_KEYS');

/** Encrypts and decrypts with one manager's key; the purpose binds a ciphertext to its record. */
export interface ManagerKeys {
  encryptFor(
    managerId: string,
    plaintext: string | Uint8Array,
    purpose: string,
  ): Promise<Uint8Array>;
  decryptFor(managerId: string, ciphertext: Uint8Array, purpose: string): Promise<Uint8Array>;
}

/**
 * shortcut: the manager-key service (stored keys, master key file) lands in its own change; until
 * then a module's encrypt/decrypt answers 501. Bind MANAGER_KEYS to that service once it exists.
 */
@Injectable()
export class UnwiredManagerKeys implements ManagerKeys {
  encryptFor(): Promise<Uint8Array> {
    return Promise.reject(new NotImplementedException('Manager keys are not available yet.'));
  }

  decryptFor(): Promise<Uint8Array> {
    return Promise.reject(new NotImplementedException('Manager keys are not available yet.'));
  }
}

@Global()
@Module({
  providers: [{ provide: MANAGER_KEYS, useClass: UnwiredManagerKeys }],
  exports: [MANAGER_KEYS],
})
export class ManagerKeysModule {}
