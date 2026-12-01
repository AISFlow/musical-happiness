/**
 * On-demand local code formatter backed by a lazy Web Worker (`code-tidy-worker.ts`).
 *
 * Neither the worker nor `tidyrs-wasm` is fetched until the user actually
 * invokes formatting for a supported language. Requests run one at a time
 * under a per-request timeout (`TIDY_TIMEOUT_MS`); a hung or trapped worker is
 * terminated and freshly re-spawned on the next request so extreme input never
 * freezes the page.
 */
import { tidyLanguageOf, type TidyLanguage } from './code-languages.ts';
import type { TidyResult, TidyWorkerMessage } from './code-tidy-types.ts';

export { tidyLanguageOf, type TidyLanguage } from './code-languages.ts';
export type { TidyFailureReason, TidyResult } from './code-tidy-types.ts';

/** Maximum time one formatting request may run once the worker is ready, in milliseconds. */
export const TIDY_TIMEOUT_MS = 5_000;

/** Maximum time the worker may take to fetch and instantiate its WASM module, in milliseconds. */
export const TIDY_INIT_TIMEOUT_MS = 30_000;

/** Pluggable formatter backend; the app uses the lazy worker, tests can inject an in-process one. */
export interface TidyFormatter {
  ready(): Promise<boolean>;
  format(lang: TidyLanguage, text: string): Promise<TidyResult>;
  stop(): void;
}

type PendingResolve = (result: TidyResult) => void;

function isTidyResult(value: unknown): value is TidyResult {
  if (typeof value !== 'object' || value === null) return false;
  const candidate = value as Record<string, unknown>;
  if (candidate.ok === true) return typeof candidate.text === 'string';
  if (candidate.ok === false) {
    return (
      typeof candidate.error === 'string' &&
      (candidate.reason === 'syntax' ||
        candidate.reason === 'timeout' ||
        candidate.reason === 'unavailable' ||
        candidate.reason === 'unsupported')
    );
  }
  return false;
}

/** Runs `tidyrs-wasm` inside a dedicated same-origin Web Worker. */
class WorkerTidyFormatter implements TidyFormatter {
  #workerPromise: Promise<Worker | undefined> | undefined;
  #activeWorker: Worker | undefined;
  readonly #waiting = new Map<number, PendingResolve>();
  #lastId = 0;

  #start(): Promise<Worker | undefined> {
    if (this.#workerPromise) return this.#workerPromise;
    const starting: Promise<Worker | undefined> = import('./code-tidy-worker.ts?worker').then(
      ({ default: TidyWorker }) => this.#boot(TidyWorker, starting),
      () => {
        if (this.#workerPromise === starting) this.#workerPromise = undefined;
        return undefined;
      },
    );
    this.#workerPromise = starting;
    return starting;
  }

  #boot(
    TidyWorker: new () => Worker,
    slot: Promise<Worker | undefined>,
  ): Promise<Worker | undefined> {
    let worker: Worker;
    try {
      worker = new TidyWorker();
    } catch {
      if (this.#workerPromise === slot) this.#workerPromise = undefined;
      return Promise.resolve(undefined);
    }
    this.#activeWorker = worker;
    return new Promise((resolveReady) => {
      let settled = false;
      const finishReady = (started: Worker | undefined): void => {
        if (settled) return;
        settled = true;
        clearTimeout(initTimer);
        if (!started) {
          worker.terminate();
          if (this.#activeWorker === worker) this.#activeWorker = undefined;
          if (this.#workerPromise === slot) this.#workerPromise = undefined;
        }
        resolveReady(started);
      };
      const initTimer = setTimeout(() => {
        finishReady(undefined);
        this.#failPending('Formatter initialization timed out');
      }, TIDY_INIT_TIMEOUT_MS);

      worker.addEventListener('message', (event: MessageEvent<TidyWorkerMessage>) => {
        const data = event.data;
        if (data.kind === 'ready') {
          finishReady(worker);
          return;
        }
        if (data.kind === 'init-error') {
          finishReady(undefined);
          this.#failPending(data.error);
          return;
        }
        const pending = this.#waiting.get(data.id);
        this.#waiting.delete(data.id);
        pending?.(
          isTidyResult(data)
            ? data.ok
              ? { ok: true, text: data.text }
              : {
                  ok: false,
                  reason: data.reason,
                  error: data.error,
                  ...(data.line !== undefined && data.column !== undefined
                    ? { line: data.line, column: data.column }
                    : {}),
                }
            : { ok: false, reason: 'unavailable', error: 'Invalid formatter response' },
        );
      });

      worker.addEventListener('error', () => {
        finishReady(undefined);
        this.stop();
      });
    });
  }

  #failPending(error: string): void {
    for (const resolve of this.#waiting.values()) {
      resolve({ ok: false, reason: 'unavailable', error });
    }
    this.#waiting.clear();
  }

  async ready(): Promise<boolean> {
    return (await this.#start()) !== undefined;
  }

  async format(lang: TidyLanguage, text: string): Promise<TidyResult> {
    const worker = await this.#start();
    if (!worker) {
      return { ok: false, reason: 'unavailable', error: 'Formatter worker unavailable' };
    }
    const id = (this.#lastId += 1);
    return new Promise((resolve) => {
      this.#waiting.set(id, resolve);
      worker.postMessage({ id, lang, text });
    });
  }

  stop(): void {
    const promise = this.#workerPromise;
    const worker = this.#activeWorker;
    this.#workerPromise = undefined;
    this.#activeWorker = undefined;
    worker?.terminate();
    void promise?.then((started) => {
      if (started && started !== worker) started.terminate();
    });
    this.#failPending('Formatter stopped');
  }
}

let activeFormatter: TidyFormatter | undefined;

/** Replaces the worker formatter for tests; pass `undefined` to restore the default lazy worker. */
export function useTidyFormatter(given: TidyFormatter | undefined): void {
  activeFormatter?.stop();
  activeFormatter = given;
}

interface TidyJob {
  lang: TidyLanguage;
  text: string;
  timeoutMs: number;
  resolve: (result: TidyResult) => void;
}

const queue: TidyJob[] = [];
let pumping = false;

async function runJob(job: TidyJob): Promise<TidyResult> {
  activeFormatter ??= new WorkerTidyFormatter();
  const working = activeFormatter;
  if (!(await working.ready())) {
    return { ok: false, reason: 'unavailable', error: 'Formatter worker unavailable' };
  }
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timedOut = new Promise<'timeout'>((resolve) => {
    timer = setTimeout(() => {
      resolve('timeout');
    }, job.timeoutMs);
  });
  const outcome = await Promise.race([working.format(job.lang, job.text), timedOut]);
  clearTimeout(timer);
  if (outcome === 'timeout') {
    working.stop();
    return { ok: false, reason: 'timeout', error: 'Formatting timed out' };
  }
  if (!outcome.ok && outcome.reason === 'unavailable') {
    // Discard potentially poisoned WASM instance so the next request spawns cleanly.
    working.stop();
  }
  return outcome;
}

async function pump(): Promise<void> {
  if (pumping) return;
  pumping = true;
  try {
    for (let job = queue.shift(); job; job = queue.shift()) {
      job.resolve(await runJob(job));
    }
  } finally {
    pumping = false;
  }
}

/**
 * Formats `text` using the local `tidyrs-wasm` worker for `storedLanguage`.
 * Returns `{ ok: false, reason: 'unsupported' }` without starting the worker
 * when the language is not supported.
 */
export function formatCode(
  storedLanguage: unknown,
  text: string,
  timeoutMs = TIDY_TIMEOUT_MS,
): Promise<TidyResult> {
  const lang = tidyLanguageOf(storedLanguage);
  if (!lang) {
    return Promise.resolve({
      ok: false,
      reason: 'unsupported',
      error: 'Unsupported language',
    });
  }
  if (text === '') return Promise.resolve({ ok: true, text: '' });
  return new Promise((resolve) => {
    queue.push({ lang, text, timeoutMs, resolve });
    void pump();
  });
}
