import type { ApiPaths } from '@bosco/api-client';

import { apiClient } from '../api';
import { problemFor } from '../people/people-api';
import type { Problem } from '../people/people-api';

type SurveysPath = ApiPaths['/api/modules/surveys/surveys'];
export type Survey = SurveysPath['get']['responses'][200]['content']['application/json'][number];
export type SurveyFields = SurveysPath['post']['requestBody']['content']['application/json'];
export type Question = SurveyFields['questions'][number];
export type QuestionResult = NonNullable<Survey['results']>[number];
export type Language = SurveyFields['language'];
type FormPath = ApiPaths['/api/public/modules/surveys/form'];
export type PublicForm = FormPath['post']['responses'][200]['content']['application/json'];

/** The survey answers that need their own wording, on top of the shared problems. */
export type SurveyProblem = Problem | 'tooMany';

function surveyProblemFor(status: number): SurveyProblem {
  // 429: the 24-hour reminder limit, or the write limit of the account.
  return status === 429 ? 'tooMany' : problemFor(status);
}

export type SurveyList =
  { kind: 'loaded'; surveys: Survey[] } | { kind: 'failed'; problem: SurveyProblem };

export async function loadSurveys(): Promise<SurveyList> {
  try {
    const { data, response } = await apiClient.GET('/api/modules/surveys/surveys');
    if (data !== undefined) return { kind: 'loaded', surveys: data };
    return { kind: 'failed', problem: surveyProblemFor(response.status) };
  } catch {
    // The API is unreachable: a transport rejection, not an answer.
    return { kind: 'failed', problem: 'failed' };
  }
}

export type SurveyLoad =
  { kind: 'loaded'; survey: Survey } | { kind: 'failed'; problem: SurveyProblem };

/** One survey with its recipients and, from 3 answers, its results. */
export async function loadSurvey(id: string): Promise<SurveyLoad> {
  try {
    const { data, response } = await apiClient.GET('/api/modules/surveys/surveys/{id}', {
      params: { path: { id } },
    });
    if (data !== undefined) return { kind: 'loaded', survey: data };
    return { kind: 'failed', problem: surveyProblemFor(response.status) };
  } catch {
    return { kind: 'failed', problem: 'failed' };
  }
}

/** A write's outcome: the survey as saved, or what went wrong. */
export type SurveyWrite =
  { kind: 'saved'; survey: Survey | null } | { kind: 'failed'; problem: SurveyProblem };

async function write(
  call: () => Promise<{ data?: Survey; response: Response }>,
): Promise<SurveyWrite> {
  try {
    const { data, response } = await call();
    if (response.ok) return { kind: 'saved', survey: data ?? null };
    return { kind: 'failed', problem: surveyProblemFor(response.status) };
  } catch {
    return { kind: 'failed', problem: 'failed' };
  }
}

const path = (id: string) => ({ params: { path: { id } } });

export function createSurvey(body: SurveyFields): Promise<SurveyWrite> {
  return write(() => apiClient.POST('/api/modules/surveys/surveys', { body }));
}

export function updateSurvey(id: string, body: SurveyFields): Promise<SurveyWrite> {
  return write(() => apiClient.PUT('/api/modules/surveys/surveys/{id}', { ...path(id), body }));
}

export function deleteSurvey(id: string): Promise<SurveyWrite> {
  return write(() => apiClient.DELETE('/api/modules/surveys/surveys/{id}', path(id)));
}

/** Opens a draft: each recipient gets a link by mail. 422 below 3 recipients. */
export function openSurvey(id: string): Promise<SurveyWrite> {
  return write(() => apiClient.POST('/api/modules/surveys/surveys/{id}/open', path(id)));
}

export function closeSurvey(id: string): Promise<SurveyWrite> {
  return write(() => apiClient.POST('/api/modules/surveys/surveys/{id}/close', path(id)));
}

/** Mails a new link to everyone without an answer; at most once per 24 hours (429). */
export function remindSurvey(id: string): Promise<SurveyWrite> {
  return write(() => apiClient.POST('/api/modules/surveys/surveys/{id}/reminders', path(id)));
}

/**
 * What the answer page got: the form, or `invalid` for any 404 (unknown, used, expired or
 * closed: one answer for all, so the page cannot tell them apart either).
 */
export type FormLoad =
  | { kind: 'loaded'; form: PublicForm }
  | { kind: 'invalid' }
  | { kind: 'failed'; problem: SurveyProblem };

export async function loadPublicForm(token: string): Promise<FormLoad> {
  try {
    const { data, response } = await apiClient.POST('/api/public/modules/surveys/form', {
      body: { token },
    });
    if (data !== undefined) return { kind: 'loaded', form: data };
    if (response.status === 404) return { kind: 'invalid' };
    return { kind: 'failed', problem: surveyProblemFor(response.status) };
  } catch {
    return { kind: 'failed', problem: 'failed' };
  }
}

/** One answer per question, in order: 1 to 5, an option index, a text, or null (left out). */
export type Answer = number | string | null;

export type AnswerOutcome =
  { kind: 'sent' } | { kind: 'invalid' } | { kind: 'failed'; problem: SurveyProblem };

type AnswersPath = ApiPaths['/api/public/modules/surveys/answers'];
type AnswerItems = AnswersPath['post']['requestBody']['content']['application/json']['answers'];

export async function sendAnswers(token: string, answers: Answer[]): Promise<AnswerOutcome> {
  try {
    const { response } = await apiClient.POST('/api/public/modules/surveys/answers', {
      // shortcut: the OpenAPI schema types each answer as an object while the API takes a
      // number, a string or null; drop the cast once the schema says so.
      body: { token, answers: answers as unknown as AnswerItems },
    });
    if (response.ok) return { kind: 'sent' };
    if (response.status === 404) return { kind: 'invalid' };
    return { kind: 'failed', problem: surveyProblemFor(response.status) };
  } catch {
    return { kind: 'failed', problem: 'failed' };
  }
}
