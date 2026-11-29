import { DynamicModule, Module } from '@nestjs/common';

import { AuthController } from './auth.controller.js';
import { AuthService, OIDC_ISSUER } from './auth.service.js';
import { SessionGuard } from './session.guard.js';
import { WriteLimiter } from './write-limit.js';

@Module({})
export class AuthModule {
  /** Sign-in with Google; global, so every feature's routes can use `SessionGuard`. */
  static register(issuer: string): DynamicModule {
    return {
      module: AuthModule,
      global: true,
      providers: [
        AuthService,
        SessionGuard,
        WriteLimiter,
        { provide: OIDC_ISSUER, useValue: issuer },
      ],
      controllers: [AuthController],
      exports: [AuthService, SessionGuard, WriteLimiter],
    };
  }
}
