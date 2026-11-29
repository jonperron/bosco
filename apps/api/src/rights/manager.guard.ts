import {
  applyDecorators,
  CanActivate,
  createParamDecorator,
  ExecutionContext,
  ForbiddenException,
  Injectable,
  UseGuards,
} from '@nestjs/common';
import { ApiCookieAuth, ApiForbiddenResponse, ApiUnauthorizedResponse } from '@nestjs/swagger';

import { SessionGuard, type AuthenticatedRequest } from '../auth/session.guard.js';

export interface ManagerRequest extends AuthenticatedRequest {
  /** The core.person id of the signed-in manager: who they are in the attachments. */
  managerId: string;
}

/**
 * Runs after SessionGuard: the account must be linked to a person, else 403 (an account created
 * before the link existed has no access to people or teams until its next sign-in links it).
 */
@Injectable()
export class ManagerGuard implements CanActivate {
  canActivate(context: ExecutionContext): boolean {
    const request = context.switchToHttp().getRequest<ManagerRequest>();
    const personId = request.account.personId;
    if (personId === null) throw new ForbiddenException('This account is linked to no person.');
    request.managerId = personId;
    return true;
  }
}

/**
 * Every route that acts on people or teams: a signed-in manager linked to a person. What they
 * may reach beyond that is checked by the service, which answers 404 for anything the manager
 * does not manage, so a route never reveals whether it exists.
 */
export function ManagerRoute(): MethodDecorator & ClassDecorator {
  return applyDecorators(
    UseGuards(SessionGuard, ManagerGuard),
    ApiCookieAuth(),
    ApiUnauthorizedResponse({ description: 'No valid session.' }),
    ApiForbiddenResponse({
      description: 'Not sent by the app itself, or the account is linked to no person.',
    }),
  );
}

/** The signed-in manager's person id, set by ManagerGuard. */
export const ManagerId = createParamDecorator(
  (_data: unknown, context: ExecutionContext): string =>
    context.switchToHttp().getRequest<ManagerRequest>().managerId,
);
