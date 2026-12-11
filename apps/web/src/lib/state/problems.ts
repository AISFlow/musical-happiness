/**
 * The errors of the data boundary: the problem details of RFC 9457 the
 * server answers with, and the `BackendError` every method of a backend
 * rejects with. `backend.ts` re-exports them.
 */
import { withoutSignatures } from '$lib/logic/signed-urls.ts';

/** The statuses the server answers an error with, as the contract lists them. */
export const ERROR_STATUSES = [
  400, 401, 403, 404, 405, 408, 409, 412, 413, 416, 422, 429, 460, 500, 503, 507,
] as const;

export type ErrorStatus = (typeof ERROR_STATUSES)[number];

/**
 * One thing of a request that was refused, and where it is: exactly one of
 * `pointer` (a JSON Pointer into the body, `/username`), `parameter` (of the
 * query or the path) and `header` says.
 */
export interface InvalidInput {
  pointer?: string;
  parameter?: string;
  header?: string;
  /** English, for logs and developers. Never shown as it is. */
  detail: string;
  /** Why, stable: `required`, `too_short`, …, or `invalid` when no finer cause is told. */
  reason: string;
}

/** The body of an error answer: the problem details of RFC 9457, as the contract has them (`Problem`). */
export interface Problem {
  /** The kind of problem, `/problems/<name>`: the same for every problem of the kind. */
  type: string;
  /** The name of the type, in English. */
  title: string;
  status: number;
  /** English, for logs and developers. Never shown as it is. */
  detail: string;
  /** The request, as a URN of its identifier. */
  instance?: string;
  /** A stable reason within the status, for choosing the text to show. */
  reason?: string;
  /** What of the request was refused, one entry for each. */
  errors?: InvalidInput[];
  limit?: number;
  requestId?: string;
  /** Seconds, with 429. */
  retryAfter?: number;
  /** The organization to sign in to through its provider, with the reason `sso_required`. */
  orgId?: string;
}

/** The problems of the statuses as the server names them: the last part of `type`, and the title. */
const STATUS_PROBLEMS: Record<ErrorStatus, readonly [name: string, title: string]> = {
  400: ['bad-request', 'Bad request'],
  401: ['unauthorized', 'No valid session'],
  403: ['forbidden', 'Forbidden'],
  404: ['not-found', 'Not found'],
  405: ['method-not-allowed', 'Method not allowed'],
  408: ['request-timeout', 'Request timeout'],
  409: ['conflict', 'Conflict'],
  412: ['precondition-failed', 'Precondition failed'],
  413: ['payload-too-large', 'Payload too large'],
  416: ['range-not-satisfiable', 'Range not satisfiable'],
  422: ['unprocessable-entity', 'Unprocessable entity'],
  429: ['rate-limited', 'Too many requests'],
  460: ['checksum-mismatch', 'Checksum mismatch'],
  500: ['internal', 'Internal server error'],
  503: ['service-unavailable', 'Service unavailable'],
  507: ['insufficient-storage', 'Insufficient storage'],
};

/** The problem the server answers with for a status that has no `reason`. */
export function problemOf(status: ErrorStatus, detail: string): Problem {
  const [name, title] = STATUS_PROBLEMS[status];
  return { type: `/problems/${name}`, title, status, detail };
}

/** The entry of `errors` for a member of the request body, by its name. */
export function refusedMember(member: string, detail: string, reason = 'invalid'): InvalidInput {
  return { pointer: `/${member.replaceAll('~', '~0').replaceAll('/', '~1')}`, detail, reason };
}

/** What every method of the backend rejects with. */
export class BackendError extends Error {
  /** 0 when no answer arrived at all. */
  readonly status: ErrorStatus | 0;
  /** The kind of problem; `about:blank` when the answer named none (RFC 9457, 4.2). */
  readonly type: string;
  readonly reason: string | undefined;
  /** What of the request was refused; empty when the error is about nothing of it. */
  readonly errors: readonly InvalidInput[];
  readonly limit: number | undefined;
  readonly retryAfter: number | undefined;
  /** The server's name for the request, to report a failure by. */
  readonly requestId: string | undefined;
  /** The organization to sign in to through its provider, with the reason `sso_required`. */
  readonly orgId: string | undefined;

  constructor(status: ErrorStatus | 0, problem?: Partial<Problem>) {
    // A signed URL in what the server or the bucket said is not shown or reported.
    super(
      withoutSignatures(
        problem?.detail ?? problem?.title ?? (status === 0 ? 'no answer' : `status ${status}`),
      ),
    );
    this.name = 'BackendError';
    this.status = status;
    this.type = problem?.type ?? 'about:blank';
    this.reason = problem?.reason;
    this.errors = problem?.errors ?? [];
    this.limit = problem?.limit;
    this.retryAfter = problem?.retryAfter;
    this.requestId = problem?.requestId;
    this.orgId = problem?.orgId;
  }

  /** The entry of `errors` about the member of the request body at this JSON Pointer, if there is one. */
  refusalAt(pointer: string): InvalidInput | undefined {
    return this.errors.find((entry) => entry.pointer === pointer);
  }
}

export function isBackendError(error: unknown): error is BackendError {
  return error instanceof BackendError;
}

/**
 * The organization that takes no password, when that is what a refusal
 * says: the session is good, and what is the organization's opens for one
 * made through its single sign-on (401, `sso_required`).
 */
export function ssoOrgOf(error: unknown): string | undefined {
  return isBackendError(error) && error.status === 401 && error.reason === 'sso_required'
    ? error.orgId
    : undefined;
}

/**
 * The reader's own space takes only a session made with the account's password,
 * which this one was not (401, `password_sign_in_required`): the session is good.
 */
export function isPasswordSignInRequired(error: unknown): error is BackendError {
  return (
    isBackendError(error) && error.status === 401 && error.reason === 'password_sign_in_required'
  );
}

/**
 * The session is over (401), which an organization asking for its single
 * sign-on, or an own space asking for the password, is not.
 */
export function isSignedOut(error: unknown): error is BackendError {
  return (
    isBackendError(error) &&
    error.status === 401 &&
    error.reason !== 'sso_required' &&
    error.reason !== 'password_sign_in_required'
  );
}

/**
 * The session is of an account that waits to be deleted (401,
 * `account_deletion_pending`): it opens nothing but taking that back.
 */
export function isLeaving(error: unknown): error is BackendError {
  return (
    isBackendError(error) && error.status === 401 && error.reason === 'account_deletion_pending'
  );
}

/**
 * How the session is over, when that is what a refusal says: nobody is
 * signed in (`signedOut`), or the account waits to be deleted (`leaving`).
 */
export function sessionOver(error: unknown): 'signedOut' | 'leaving' | undefined {
  if (isLeaving(error)) return 'leaving';
  return isSignedOut(error) ? 'signedOut' : undefined;
}

/** The stored version differs from the one the write was based on. */
export function isConflict(error: unknown): error is BackendError {
  return isBackendError(error) && error.status === 409;
}

/** `/api/v1/operator/*` requires recent password confirmation (`POST /users/me/password/confirm`). */
export function isPasswordConfirmationRequired(error: unknown): error is BackendError {
  return (
    isBackendError(error) &&
    error.status === 403 &&
    error.reason === 'password_confirmation_required'
  );
}

/** Personal data processing is suspended under PIPA Article 37 (403 `processing_suspended`). */
export function isProcessingSuspended(error: unknown): error is BackendError {
  return isBackendError(error) && error.status === 403 && error.reason === 'processing_suspended';
}

/** Instance administrator privilege is required (403 `admin_required`). */
export function isAdminRequired(error: unknown): error is BackendError {
  return isBackendError(error) && error.status === 403 && error.reason === 'admin_required';
}

/** The reason of the refusal of a large body for room. */
export const LARGE_BODIES_BUSY = 'large_bodies_busy';

/** The reason of the refusal of a large body for pace. */
export const REQUEST_TOO_SLOW = 'request_too_slow';

/** The reason of the refusal of a request sent again under another account than its own. */
export const ANOTHER_ACCOUNT = 'another_account';

/** Whether `error` refused a request sent again, as another account signed in meanwhile. */
export function anotherAccount(error: unknown): boolean {
  if (typeof error !== 'object' || error === null) return false;
  const { status, reason } = error as { status?: unknown; reason?: unknown };
  return status === 412 && reason === ANOTHER_ACCOUNT;
}

/**
 * Whether `error` is a refusal of a large body for room or pace, or of one sent
 * again under another account: nothing was done, and the change is still the
 * reader's, not to be taken back.
 */
export function keepsWhatWasWritten(error: unknown): boolean {
  if (typeof error !== 'object' || error === null) return false;
  const { status, reason } = error as { status?: unknown; reason?: unknown };
  return (
    (status === 429 && reason === LARGE_BODIES_BUSY) ||
    (status === 408 && reason === REQUEST_TOO_SLOW) ||
    anotherAccount(error)
  );
}

/*
 * The waits before a large write the server did not read is sent again
 * (`api/large-bodies.ts`): by its writer (`KeptSaves`) or by `Http`.
 */

/** The longest wait before one more try, in seconds: the most the server asks for. */
const LONGEST_WAIT_SECONDS = 60;

/** The first wait the tries double from, in seconds, where the server asks for less. */
const FIRST_WAIT_SECONDS = 2;

/** How long a request is sent again for, from its refusal, before it is told: five minutes. */
export const RESEND_FOR_MS = 5 * 60 * 1000;

/**
 * How long to wait before sending a refused request once more, in milliseconds,
 * after `tries` tries: `undefined` for a refusal that is no large body's.
 */
export function resendWait(error: unknown, tries: number): number | undefined {
  if (!keepsWhatWasWritten(error) || anotherAccount(error)) return undefined;
  const doubled = FIRST_WAIT_SECONDS * 2 ** tries;
  const refused = error as BackendError;
  const asked = refused.status === 429 ? (refused.retryAfter ?? 1) : 0;
  return Math.min(Math.max(asked, doubled, 1), LONGEST_WAIT_SECONDS) * 1000;
}
