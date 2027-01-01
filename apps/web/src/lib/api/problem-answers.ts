/**
 * The refusals of the server's API (`contracts/openapi.json`), read from its
 * answers as `BackendError`: the problem details of the body where it has
 * them (RFC 9457), and the status and the header where it has none.
 */
import {
  BackendError,
  ERROR_STATUSES,
  type ErrorStatus,
  type InvalidInput,
  type Problem,
} from '../state/backend.ts';

/** The media type of the server's error answers (RFC 9457). */
export const PROBLEM = 'application/problem+json';

/** The status an error answer is told by. One the boundary does not know is read as the server's own failure. */
function errorStatus(status: number): ErrorStatus {
  return (ERROR_STATUSES as readonly number[]).includes(status) ? (status as ErrorStatus) : 500;
}

const isText = (value: unknown): value is string => typeof value === 'string';
const isCount = (value: unknown): value is number => typeof value === 'number';

/** The entries of `errors` that say where they are and why; anything else is left out. */
function invalidInputs(value: unknown): InvalidInput[] {
  if (!Array.isArray(value)) return [];
  const entries: InvalidInput[] = [];
  for (const item of value as unknown[]) {
    if (typeof item !== 'object' || item === null) continue;
    const { pointer, parameter, header, reason } = item as Record<string, unknown>;
    if (!isText(reason)) continue;
    entries.push({
      ...(isText(pointer) ? { pointer } : {}),
      ...(isText(parameter) ? { parameter } : {}),
      ...(isText(header) ? { header } : {}),
      reason,
    });
  }
  return entries;
}

/**
 * The server's problem details of an error answer. An answer that is not one
 * (a proxy's page in the server's place, say) has only its status to go by.
 */
async function problemOf(response: Response): Promise<Partial<Problem> | undefined> {
  if (!(response.headers.get('Content-Type') ?? '').startsWith(PROBLEM)) return undefined;
  let body: unknown;
  try {
    body = await response.json();
  } catch {
    return undefined;
  }
  if (typeof body !== 'object' || body === null) return undefined;
  const { type, title, detail, reason, errors, limit, retryAfter, requestId, orgId } =
    body as Record<string, unknown>;
  return {
    ...(isText(type) ? { type } : {}),
    ...(isText(title) ? { title } : {}),
    ...(isText(detail) ? { detail } : {}),
    ...(isText(reason) ? { reason } : {}),
    errors: invalidInputs(errors),
    ...(isCount(limit) ? { limit } : {}),
    ...(isCount(retryAfter) ? { retryAfter } : {}),
    ...(isText(requestId) ? { requestId } : {}),
    ...(isText(orgId) ? { orgId } : {}),
  };
}

/**
 * The refusal an answer that is no success stands for, read from its body.
 * Every request reads its errors here; so does a caller that made its own
 * request (a download read as it arrives, `download.ts`).
 */
export async function errorOf(response: Response): Promise<BackendError> {
  const problem = await problemOf(response);
  const retryAfter = problem?.retryAfter ?? retryAfterOf(response.headers.get('Retry-After'));
  return new BackendError(
    errorStatus(response.status),
    retryAfter === undefined ? problem : { ...problem, retryAfter },
  );
}

/**
 * The seconds a `Retry-After` header asks to wait, where the body names none: a count of
 * seconds, or the HTTP date to wait until.
 */
function retryAfterOf(header: string | null): number | undefined {
  const value = header?.trim() ?? '';
  if (/^\d{1,9}$/.test(value)) return Number(value);
  const at = value === '' ? Number.NaN : Date.parse(value);
  return Number.isNaN(at) ? undefined : Math.max(0, Math.ceil((at - Date.now()) / 1000));
}
