/**
 * Requests to the server's API (`contracts/openapi.json`): its paths, the
 * header a changing request needs, and its errors as `BackendError`.
 *
 * The session is the cookie the server set at login. The browser sends it by
 * itself on a request to the page's own origin; a script never sees it. A
 * changing request goes in `fetch`'s default mode, `cors`: the server sends
 * its pages with `Referrer-Policy: no-referrer`, and under that policy any
 * other mode writes `Origin: null`, which the server refuses (the contract's
 * preamble, "Requests that change something").
 */
import { deviceTimeZone } from '../regional.ts';
import {
  BackendError,
  ERROR_STATUSES,
  sessionOver,
  type ErrorStatus,
  type InvalidInput,
  type Problem,
} from '../state/backend.ts';

import type { paths } from './contract.ts';
import { ImportRoom } from './import-room.ts';
import { ACCOUNT_HEADER, Resends, waitToResend } from './large-bodies.ts';
import { untilStaying } from './leaving.ts';
import type { FileForm } from './upload-name.ts';

/** The paths of the contract, as they are written there. */
export type ApiPath = keyof paths;

/** The media type of the server's error answers (RFC 9457). */
const PROBLEM = 'application/problem+json';

/** The header that tells the server the time zone of the device (the contract's `X-Fvoci-Time-Zone`). */
export const TIME_ZONE_HEADER = 'X-Fvoci-Time-Zone';

/** The status an error answer is told by. One the boundary does not know is read as the server's own failure. */
function errorStatus(status: number): ErrorStatus {
  return (ERROR_STATUSES as readonly number[]).includes(status) ? (status as ErrorStatus) : 500;
}

/**
 * Whether `headers` make the request conditional (`If-None-Match`, its name in
 * any case, as header names are): a `304` is then an answer, not a failure.
 */
const asksIfChanged = (headers: Record<string, string>): boolean =>
  Object.keys(headers).some((name) => name.toLowerCase() === 'if-none-match');

const isText = (value: unknown): value is string => typeof value === 'string';
const isCount = (value: unknown): value is number => typeof value === 'number';

/** The entries of `errors` that say where they are and why; anything else is left out. */
function invalidInputs(value: unknown): InvalidInput[] {
  if (!Array.isArray(value)) return [];
  const entries: InvalidInput[] = [];
  for (const item of value as unknown[]) {
    if (typeof item !== 'object' || item === null) continue;
    const { pointer, parameter, header, detail, reason } = item as Record<string, unknown>;
    if (!isText(reason)) continue;
    entries.push({
      ...(isText(pointer) ? { pointer } : {}),
      ...(isText(parameter) ? { parameter } : {}),
      ...(isText(header) ? { header } : {}),
      detail: isText(detail) ? detail : '',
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

export interface RequestOptions {
  method?: 'GET' | 'HEAD' | 'OPTIONS' | 'POST' | 'PATCH' | 'PUT' | 'DELETE';
  /** Query parameters; an undefined one is left out. */
  query?: Record<string, string | number | undefined>;
  /** Sent as JSON. */
  json?: unknown;
  /** Sent as they are (`application/octet-stream`), in place of `json`. */
  bytes?: Blob;
  /** Sent as `multipart/form-data`, in place of `json` or `bytes`: a file's (`fileForm`). */
  form?: FileForm;
  /** More headers. */
  headers?: Record<string, string>;
  /** Gives the request up; it then rejects with the signal's reason. */
  signal?: AbortSignal;
  /** Sent even as the page goes (a small request: the browser takes 64 KiB of them at once). */
  keepalive?: boolean;
  /**
   * Changes nothing, though not a GET (what it asks for goes in a body): while the
   * page may be going, it waits as a GET does (`leaving.ts`).
   */
  reads?: boolean;
  /**
   * How the browser's own cache takes part (`fetch`'s `cache`). A request
   * that carries `If-None-Match` is answered `304` as a success: the caller
   * asked for it and holds what it stands for.
   */
  cache?: RequestCache;
  /**
   * Success replaces the session cookie (`Set-Cookie`): concurrent requests
   * refused as signed out under the previous cookie wait for this to settle
   * and retry under the new cookie.
   */
  rotates?: boolean;
  /**
   * Whether a large body the server did not read for room or pace is sent again
   * here for a while (`large-bodies.ts`): false where the caller keeps what was
   * written and sends it again itself, and for a write in a block's turn, which
   * would hold the block's later writes behind it.
   */
  resends?: boolean;
  /** The account the request is sent as, sent again by its writer (`ACCOUNT_HEADER`). */
  account?: string;
  /**
   * Told `true` each time the request goes out, and `false` when its answer is a refusal
   * it waits to be sent again after: between the two the server may be acting on it.
   */
  onOut?: (out: boolean) => void;
}

/** How `Http.#send` sends: what of `RequestOptions` its loop reads, and whether an abort is thrown. */
type SendOptions = Pick<RequestOptions, 'rotates' | 'signal' | 'resends' | 'onOut'> & {
  rethrowAbort: boolean;
  conditional?: boolean;
  /** Carries a file's bytes: not sent again for the server's room (`import-room.ts`). */
  bytes?: boolean;
};

/**
 * Maximum retries a request may make for back-to-back session-cookie rotations
 * (e.g. setting a first password immediately followed by confirming it).
 */
const MAX_ROTATION_RETRIES = 2;

function abortError(signal: AbortSignal): Error {
  return signal.reason instanceof Error ? signal.reason : new DOMException('Aborted', 'AbortError');
}

function waitWithAbort(promise: Promise<unknown>, signal?: AbortSignal): Promise<void> {
  if (!signal) return promise.then(() => undefined);
  if (signal.aborted) return Promise.reject(abortError(signal));
  return new Promise((resolve, reject) => {
    const onAbort = (): void => {
      reject(abortError(signal));
    };
    const cleanup = (): void => {
      signal.removeEventListener('abort', onAbort);
    };
    signal.addEventListener('abort', onAbort, { once: true });
    promise.then(
      () => {
        cleanup();
        resolve();
      },
      (error: unknown) => {
        cleanup();
        reject(error instanceof Error ? error : new Error(String(error)));
      },
    );
  });
}

/**
 * Starts a read once the page stays where it is: one asked for while the page
 * is on its way to another (`leaving.ts`) waits until it stays after all, or
 * is never sent; given up meanwhile, it rejects with `signal`'s reason as it
 * was given, as `fetch` does.
 */
function whenStaying(
  send: () => Promise<Response>,
  signal: AbortSignal | undefined,
): Promise<Response> {
  const staying = untilStaying();
  if (!staying) return send();
  if (!signal) return staying.then(send);
  return new Promise<void>((resolve, reject) => {
    const giveUp = (): void => {
      // The reason the caller gave, whatever it is: a string, an object, an error.
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors
      reject(signal.reason);
    };
    if (signal.aborted) {
      giveUp();
      return;
    }
    signal.addEventListener('abort', giveUp, { once: true });
    void staying.then(() => {
      signal.removeEventListener('abort', giveUp);
      resolve();
    });
  }).then(send);
}

/** Talks to one server: the one the page came from, under the path the app is served at. */
export class Http {
  /** The path the app is served under, without a trailing slash: `''` at the root. */
  readonly basePath: string;
  /** Whether the session's cookie goes along: not for a reader by a board's link. */
  readonly #credentials: RequestCredentials;
  /** Count of session-cookie rotations that have succeeded on this client. */
  #rotation = 0;
  /** In-flight requests whose success replaces the session cookie. */
  readonly #rotations = new Set<Promise<void>>();
  /**
   * The account the page is signed in as, where known: a request sent again
   * here says it is that of the account it was refused under.
   */
  account: () => string | undefined = () => undefined;

  constructor(basePath: string, credentials: RequestCredentials = 'same-origin') {
    this.basePath = basePath.replace(/\/$/, '');
    this.#credentials = credentials;
  }

  /** The address of an API path, its `{name}` parts filled in from `params`. */
  url(path: ApiPath, params: Record<string, string> = {}, query: RequestOptions['query'] = {}) {
    const filled = path.replace(/\{(\w+)\}/g, (_, name: string) => {
      const value = params[name];
      if (value === undefined) throw new Error(`no value for {${name}} in ${path}`);
      return encodeURIComponent(value);
    });
    const search = new URLSearchParams();
    for (const [name, value] of Object.entries(query)) {
      if (value !== undefined) search.set(name, String(value));
    }
    const text = search.toString();
    return `${this.basePath}${filled}${text ? `?${text}` : ''}`;
  }

  async #trackRotation<T>(run: () => Promise<T>): Promise<T> {
    let settled = (): void => undefined;
    const done = new Promise<void>((resolve) => {
      settled = resolve;
    });
    this.#rotations.add(done);
    try {
      const result = await run();
      this.#rotation += 1;
      return result;
    } finally {
      this.#rotations.delete(done);
      settled();
    }
  }

  async #rotatedSince(
    epoch: number,
    pending: readonly Promise<void>[],
    noAnswer: string,
    { signal, rethrowAbort, onOut }: SendOptions,
  ): Promise<boolean> {
    const waiting = new Set([...pending, ...this.#rotations]);
    if (waiting.size > 0) {
      // Refused, the request holds nothing at the server while it waits to be sent again.
      onOut?.(false);
      try {
        await waitWithAbort(Promise.all(waiting), signal);
      } catch (error) {
        if (rethrowAbort) throw error;
        throw new BackendError(0, { detail: noAnswer });
      }
    }
    return this.#rotation !== epoch;
  }

  async #fetch(
    send: () => Promise<Response>,
    noAnswer: string,
    signal: AbortSignal | undefined,
    rethrowAbort: boolean,
  ): Promise<Response> {
    try {
      return await send();
    } catch (error) {
      if (rethrowAbort && signal?.aborted) throw error;
      throw new BackendError(0, { detail: noAnswer });
    }
  }

  /**
   * Sends one request, retrying when a concurrent session-cookie rotation
   * (`rotates`) succeeded while this request was sent under the previous cookie,
   * for a while when the server had no room for an import (`import-room.ts`), and,
   * unless `resends` is false, after a wait when the server did not read a large
   * body for room or pace, for five minutes from the refusal (`large-bodies.ts`), as
   * the account it was refused under. Genuine session loss (no rotation, or still
   * 401 after rotation) throws as is.
   */
  async #send(
    send: (account?: string) => Promise<Response>,
    noAnswer: string,
    options: SendOptions,
  ): Promise<Response> {
    const answered = (response: Response) =>
      response.ok || (options.conditional === true && response.status === 304);
    if (options.rotates) {
      return this.#trackRotation(async () => {
        const response = await this.#fetch(send, noAnswer, options.signal, options.rethrowAbort);
        if (!answered(response)) throw await errorOf(response);
        return response;
      });
    }
    const resends = new Resends();
    // Counted apart from the waits for room, which do not use up a rotation's resends.
    let [rotationRetries, account] = [0, undefined as string | undefined];
    const importRoom = new ImportRoom(options.bytes !== true);
    for (;;) {
      const epoch = this.#rotation;
      const pending = [...this.#rotations];
      options.onOut?.(true);
      const response = await this.#fetch(
        () => send(account),
        noAnswer,
        options.signal,
        options.rethrowAbort,
      );
      if (answered(response)) return response;
      const error = await errorOf(response);
      const again = (): void => {
        options.onOut?.(false);
      };
      if (
        rotationRetries < MAX_ROTATION_RETRIES &&
        sessionOver(error) === 'signedOut' &&
        (await this.#rotatedSince(epoch, pending, noAnswer, options))
      ) {
        rotationRetries += 1;
        continue;
      }
      if (await importRoom.resendAfter(error, options.signal, again)) continue;
      const wait = options.resends === false ? undefined : resends.next(error);
      if (wait === undefined) throw error;
      account ??= this.account();
      again();
      await waitToResend(wait, options.signal);
    }
  }

  /** Reads the bytes at a path (a file), until `signal` gives up. Rejects as `request` does. */
  async bytes(
    path: ApiPath,
    params: Record<string, string> = {},
    query: RequestOptions['query'] = {},
    signal?: AbortSignal,
  ): Promise<Blob> {
    const address = this.url(path, params, query);
    const response = await this.#send(
      () => whenStaying(() => fetch(address, { credentials: this.#credentials, signal }), signal),
      `GET ${path}: no answer`,
      { signal, rethrowAbort: false },
    );
    return response.blob();
  }

  /** Sends a request and gives back the answer that is a success; rejects as `request` does. */
  async #sent(
    path: ApiPath,
    params: Record<string, string>,
    options: RequestOptions,
  ): Promise<Response> {
    const method = options.method ?? 'GET';
    const headers: Record<string, string> = { Accept: `application/json, ${PROBLEM}` };
    const safe = method === 'GET' || method === 'HEAD' || method === 'OPTIONS';
    if (!safe) headers['X-Requested-With'] = 'XMLHttpRequest';
    // Where the reader's settings leave their time zone to the device, the server
    // reckons the day of what it writes for them (a welcome board, a copy of a template)
    // in this one: before they have set one, only the request can say.
    const zone = deviceTimeZone();
    if (zone !== undefined) headers[TIME_ZONE_HEADER] = zone;
    Object.assign(headers, options.headers);
    let body: string | Blob | FormData | undefined;
    if (options.form !== undefined) {
      body = options.form;
    } else if (options.bytes !== undefined) {
      headers['Content-Type'] ??= 'application/octet-stream';
      body = options.bytes;
    } else if (options.json !== undefined) {
      headers['Content-Type'] ??= 'application/json';
      body = JSON.stringify(options.json);
    }
    if (options.account !== undefined) headers[ACCOUNT_HEADER] = options.account;
    const address = this.url(path, params, options.query);
    const send = (account?: string) =>
      fetch(address, {
        method,
        headers: account === undefined ? headers : { ...headers, [ACCOUNT_HEADER]: account },
        body,
        credentials: this.#credentials,
        signal: options.signal,
        keepalive: options.keepalive,
        ...(options.cache === undefined ? {} : { cache: options.cache }),
      });
    // A change goes at once, as one sent as the page goes (`keepalive`) does: held
    // back, it would be lost to a page that goes.
    const read = (safe || options.reads === true) && options.keepalive !== true;
    return this.#send(
      (account) => (read ? whenStaying(() => send(account), options.signal) : send(account)),
      `${method} ${path}: no answer`,
      {
        rotates: options.rotates,
        signal: options.signal,
        rethrowAbort: true,
        conditional: asksIfChanged(headers),
        resends: options.resends,
        bytes: options.form !== undefined || options.bytes !== undefined,
        onOut: options.onOut,
      },
    );
  }

  /**
   * Sends a request and gives back the answer as it comes, for a caller that
   * reads its body itself (a stream of events, `options.headers` asking for
   * it). Rejects as `request` does, before any of the body is read.
   */
  respond(
    path: ApiPath,
    params: Record<string, string> = {},
    options: RequestOptions = {},
  ): Promise<Response> {
    return this.#sent(path, params, options);
  }

  /**
   * Sends a request and reads the answer: its JSON, or undefined for 204.
   * Rejects with a `BackendError`: the server's problem details, or status 0
   * when no answer came.
   */
  async request<T>(
    path: ApiPath,
    params: Record<string, string> = {},
    options: RequestOptions = {},
  ): Promise<T> {
    const method = options.method ?? 'GET';
    const response = await this.#sent(path, params, options);
    // 204 says nothing, and 202 that the work waits for something (an address to
    // be confirmed): neither has a body.
    if (response.status === 204 || response.status === 202) return undefined as T;
    try {
      return (await response.json()) as T;
    } catch {
      // Something between answered in the server's place (a proxy's page, say).
      throw new BackendError(0, { detail: `${method} ${path}: not the server's answer` });
    }
  }
}
