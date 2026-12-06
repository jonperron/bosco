import type { TFunction } from 'i18next';

import type { FeedFailure } from './feeds-api';

/** The words of a failure; the HTTP status and the wait fill the messages that name them. */
export function feedProblemText(t: TFunction, failure: FeedFailure): string {
  return t(`feeds.problem.${failure.problem}`, {
    status: failure.httpStatus ?? '',
    seconds: failure.retryAfterSeconds ?? 60,
  });
}
