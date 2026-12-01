import {
  CanActivate,
  Controller,
  Get,
  HttpCode,
  Inject,
  Injectable,
  NotFoundException,
  Post,
  Query,
  Req,
  Res,
  UseGuards,
} from '@nestjs/common';
import {
  ApiCookieAuth,
  ApiForbiddenResponse,
  ApiFoundResponse,
  ApiNoContentResponse,
  ApiNotFoundResponse,
  ApiOkResponse,
  ApiProperty,
  ApiQuery,
  ApiTooManyRequestsResponse,
  ApiUnauthorizedResponse,
} from '@nestjs/swagger';

import type { CookieOptions, Request, Response } from 'express';

import {
  AuthService,
  LOGIN_TRANSACTION_SECONDS,
  SESSION_LIFETIME_SECONDS,
  type AuthMode,
  type LoginRefusal,
  type LoginTransaction,
} from './auth.service.js';
import {
  assertOwnOriginOnWrite,
  readCookie,
  SESSION_COOKIE,
  SessionGuard,
  TOO_MANY_WRITES,
  TRANSACTION_COOKIE,
  type AuthenticatedRequest,
} from './session.guard.js';

/** The signed-in manager's account, and whether the app has sign-in at all. */
export class MeResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  id!: string;

  @ApiProperty({ type: String, example: 'manager@example.com' })
  email!: string;

  @ApiProperty({ type: String, example: 'Alex Martin' })
  displayName!: string;

  @ApiProperty({
    enum: ['local', 'google'],
    enumName: 'AuthMode',
    description: 'local: one implicit manager, no sign-in or sign-out; google: Google sign-in.',
  })
  mode!: AuthMode;

  @ApiProperty({
    type: String,
    format: 'uuid',
    nullable: true,
    description:
      'The person this account is linked to: its own export and erasure use this id ' +
      '(/api/people/{id}). Null when the account is linked to no person.',
  })
  personId!: string | null;
}

const NO_SIGN_IN = 'Local mode: there is no sign-in.';

/** The Google-only routes do not exist in local mode: 404 before the handler touches anything. */
@Injectable()
class GoogleModeOnly implements CanActivate {
  constructor(@Inject(AuthService) private readonly auth: AuthService) {}

  canActivate(): boolean {
    if (this.auth.mode === 'local') throw new NotFoundException();
    return true;
  }
}

export const COOKIE_BASE: CookieOptions = {
  httpOnly: true,
  secure: true,
  sameSite: 'lax',
  path: '/',
};

function parseTransaction(raw: string | null): LoginTransaction | null {
  if (raw === null) return null;
  try {
    const value: unknown = JSON.parse(Buffer.from(raw, 'base64url').toString());
    if (typeof value !== 'object' || value === null) return null;
    const { state, nonce, codeVerifier, silent } = value as Record<string, unknown>;
    if (typeof state !== 'string' || typeof nonce !== 'string') return null;
    if (typeof codeVerifier !== 'string') return null;
    // A cookie set before silent sign-in existed has no flag: a normal sign-in.
    return { state, nonce, codeVerifier, silent: silent === true };
  } catch {
    return null;
  }
}

@Controller('auth')
export class AuthController {
  constructor(@Inject(AuthService) private readonly auth: AuthService) {}

  private get publicUrl(): string {
    return this.auth.googleSetting('PUBLIC_URL');
  }

  /** Back to the web app; the error code says nothing about which check failed. */
  private toWebApp(response: Response, refusal?: LoginRefusal): void {
    // signedOut: a silent sign-in that did not work shows the plain signed-out app, no error.
    const query = refusal === undefined || refusal === 'signedOut' ? '' : `?auth_error=${refusal}`;
    response.redirect(302, `${this.publicUrl}/${query}`);
  }

  @Get('login')
  @ApiFoundResponse({ description: 'Redirect to Google, or back to the app on failure.' })
  @ApiQuery({
    name: 'silent',
    required: false,
    enum: ['1'],
    description:
      'Re-sign-in after an expired session: asks Google for no prompt (prompt=none); if Google ' +
      'needs the manager to act, the app comes back signed out, with no error.',
  })
  @UseGuards(GoogleModeOnly)
  @ApiNotFoundResponse({ description: NO_SIGN_IN })
  async login(@Query('silent') silent: unknown, @Res() response: Response): Promise<void> {
    const started = await this.auth.startLogin(silent === '1');
    if (started === null) {
      this.toWebApp(response, 'failed');
      return;
    }
    const value = Buffer.from(JSON.stringify(started.transaction)).toString('base64url');
    response.cookie(TRANSACTION_COOKIE, value, {
      ...COOKIE_BASE,
      maxAge: LOGIN_TRANSACTION_SECONDS * 1000,
    });
    response.redirect(302, started.url);
  }

  @Get('callback')
  @ApiFoundResponse({ description: 'Back to the app, signed in or with ?auth_error=.' })
  @UseGuards(GoogleModeOnly)
  @ApiNotFoundResponse({ description: NO_SIGN_IN })
  async callback(@Req() request: Request, @Res() response: Response): Promise<void> {
    const transaction = parseTransaction(readCookie(request, TRANSACTION_COOKIE));
    response.clearCookie(TRANSACTION_COOKIE, COOKIE_BASE);
    if (transaction === null) {
      this.toWebApp(response, 'failed');
      return;
    }
    const outcome = await this.auth.finishLogin(
      new URL(request.originalUrl, this.publicUrl),
      transaction,
      readCookie(request, SESSION_COOKIE),
    );
    if (!outcome.ok) {
      this.toWebApp(response, outcome.reason);
      return;
    }
    response.cookie(SESSION_COOKIE, outcome.token, {
      ...COOKIE_BASE,
      maxAge: SESSION_LIFETIME_SECONDS * 1000,
    });
    this.toWebApp(response);
  }

  @Get('me')
  @UseGuards(SessionGuard)
  @ApiCookieAuth()
  @ApiOkResponse({ type: MeResponse })
  @ApiUnauthorizedResponse({ description: 'No valid session.' })
  me(@Req() request: AuthenticatedRequest): MeResponse {
    const { id, email, displayName, personId } = request.account;
    return { id, email, displayName, mode: this.auth.mode, personId };
  }

  @Post('logout')
  @HttpCode(204)
  @ApiNoContentResponse({ description: 'Signed out; the session no longer exists.' })
  @ApiForbiddenResponse({ description: 'Not sent by the app itself (Origin check).' })
  @UseGuards(GoogleModeOnly)
  @ApiNotFoundResponse({ description: NO_SIGN_IN })
  async logout(
    @Req() request: Request,
    @Res({ passthrough: true }) response: Response,
  ): Promise<void> {
    assertOwnOriginOnWrite(request, this.publicUrl);
    const token = readCookie(request, SESSION_COOKIE);
    if (token !== null) await this.auth.logout(token);
    response.clearCookie(SESSION_COOKIE, COOKIE_BASE);
  }

  @Post('logout-everywhere')
  @HttpCode(204)
  @ApiNoContentResponse({
    description: 'Signed out everywhere: every session of the account ended.',
  })
  @ApiForbiddenResponse({ description: 'Not sent by the app itself (Origin check).' })
  @ApiUnauthorizedResponse({ description: 'No valid session.' })
  @ApiTooManyRequestsResponse(TOO_MANY_WRITES)
  @UseGuards(GoogleModeOnly, SessionGuard)
  @ApiCookieAuth()
  @ApiNotFoundResponse({ description: NO_SIGN_IN })
  async logoutEverywhere(
    @Req() request: AuthenticatedRequest,
    @Res({ passthrough: true }) response: Response,
  ): Promise<void> {
    await this.auth.logoutEverywhere(request.account.id);
    response.clearCookie(SESSION_COOKIE, COOKIE_BASE);
  }
}
