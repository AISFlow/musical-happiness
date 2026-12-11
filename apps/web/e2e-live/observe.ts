/**
 * Watches what a page is sent and shows (the JSON of the API, the frames of its
 * WebSocket, the screens the test asks for) and fails if any of it holds what belongs
 * to another organization.
 */

/** Playwright's `failure().errorText` of a request the page gave up: `AbortController.abort()`. */
const GIVEN_UP = 'net::ERR_ABORTED';

/** The parts of Playwright's `Frame` the observer reads. */
export type ObservedFrame = object;

/** The parts of Playwright's `Request` the observer reads. */
export interface ObservedRequest {
  url(): string;
  method(): string;
  isNavigationRequest(): boolean;
  frame(): ObservedFrame;
  failure(): { errorText: string } | null;
}

/** The parts of Playwright's `Response` the observer reads. */
export interface ObservedResponse {
  url(): string;
  status(): number;
  headers(): Record<string, string>;
  text(): Promise<string>;
  request(): ObservedRequest;
}

/** The parts of Playwright's `APIResponse` the observer reads. */
export interface ObservedFetch {
  status(): number;
  text(): Promise<string>;
}

/** The parts of Playwright's `WebSocket` the observer reads. */
export interface ObservedSocket {
  on(event: 'framereceived', listener: (frame: { payload: string | Buffer }) => void): unknown;
}

/** The parts of Playwright's `Page` the observer reads. */
export interface ObservedPage {
  on(event: 'request' | 'requestfailed', listener: (request: ObservedRequest) => void): unknown;
  on(event: 'response', listener: (response: ObservedResponse) => void): unknown;
  on(event: 'framenavigated', listener: (frame: ObservedFrame) => void): unknown;
  on(event: 'websocket', listener: (socket: ObservedSocket) => void): unknown;
  mainFrame(): ObservedFrame;
  locator(selector: 'body'): { innerText(): Promise<string> };
  /** The page's own `APIRequestContext`, with its cookies. */
  request: { get(url: string): Promise<ObservedFetch> };
}

/** A body of the API as the observer read it, or why it could not, and when. */
type Read =
  | { text: string }
  | { error: unknown; response: ObservedResponse; atRequest: number; atFailure: number };

/**
 * Whether the read failed as Chromium fails it for a body it no longer has, of a
 * document the page has left or of a request the page gave up: the browser no longer
 * has the resource, or no longer its data. Playwright adds its hint of a navigation to
 * every protocol error of the read, so the hint says nothing.
 */
function bodyGone(error: unknown): boolean {
  const text = String(error);
  return (
    text.includes('Protocol error (Network.getResponseBody)') &&
    (text.includes('No resource with given identifier found') ||
      text.includes('No data found for resource with given identifier'))
  );
}

export function observe(page: ObservedPage) {
  // Documents the main frame has committed to so far: a navigation of the main frame
  // that loads a new document, as the browser asks for it (a navigation request) and
  // then commits to it. A navigation within the document (`pushState`, a fragment)
  // makes no request and keeps what the browser holds of its bodies.
  let documents = 0;
  const loading = new Set<ObservedRequest>();
  const documentOf = new WeakMap<ObservedRequest, number>();
  const reads: Promise<Read>[] = [];
  const frames: string[] = [];
  const screens: string[] = [];
  page.on('request', (request) => {
    if (request.isNavigationRequest() && request.frame() === page.mainFrame()) {
      loading.add(request);
    }
    documentOf.set(request, documents);
  });
  page.on('requestfailed', (request) => {
    loading.delete(request);
  });
  page.on('framenavigated', (frame) => {
    if (frame !== page.mainFrame() || loading.size === 0) return;
    loading.clear();
    documents += 1;
  });
  page.on('response', (response) => {
    if (
      !response.url().includes('/api/v1/') ||
      !response.headers()['content-type']?.includes('json')
    ) {
      return;
    }
    const atRequest = documentOf.get(response.request()) ?? documents;
    reads.push(
      response.text().then(
        (text): Read => ({ text }),
        // When it failed: a body is taken by a navigation only once the page has left
        // the document that asked for it.
        (error: unknown): Read => ({ error, response, atRequest, atFailure: documents }),
      ),
    );
  });
  page.on('websocket', (socket) => {
    socket.on('framereceived', ({ payload }) => {
      frames.push(String(payload));
    });
  });
  /**
   * Asks the API again, as the page and with its cookies, for the body of a GET the page
   * gave up before it came, so that what the server sends there is checked all the same.
   */
  async function readAgain(response: ObservedResponse, unreadable: string): Promise<string> {
    const method = response.request().method();
    if (method !== 'GET') {
      throw new Error(`${unreadable}\n(given up, and a ${method} is not sent again)`);
    }
    let again: ObservedFetch;
    try {
      again = await page.request.get(response.url());
    } catch (error) {
      throw new Error(`${unreadable}\n(given up, and asked again: ${String(error)})`, {
        cause: error,
      });
    }
    const status = again.status();
    if (!((status >= 200 && status < 300) || status === 304)) {
      throw new Error(`${unreadable}\n(given up, and asked again: ${status})`);
    }
    return await again.text();
  }
  return {
    frames,
    async screen() {
      screens.push(await page.locator('body').innerText());
    },
    /**
     * Fails on a forbidden value in any body read, frame or screen, and in the body of
     * a GET the page gave up, asked again now; on a body that could not be read but for
     * the browser no longer having it, either as the page had gone to a new document
     * between its request and the failed read, or as the page gave the request up (the
     * app is not at fault) and it is a GET whose second asking answers; and when no body
     * the page was sent was read at all, which would make the rest true of nothing.
     */
    async assertIsolated(forbidden: string[]) {
      const bodies: string[] = [];
      const askedAgain: string[] = [];
      for (const read of await Promise.all(reads)) {
        if ('text' in read) {
          bodies.push(read.text);
          continue;
        }
        const unreadable = `unreadable response ${read.response.status()} ${read.response.url()}: ${String(read.error)}`;
        if (bodyGone(read.error)) {
          if (read.atFailure > read.atRequest) continue;
          // Playwright tells of the request's failure before the read of its body
          // fails, so the failure is known by now.
          if (read.response.request().failure()?.errorText === GIVEN_UP) {
            askedAgain.push(await readAgain(read.response, unreadable));
            continue;
          }
        }
        throw new Error(unreadable);
      }
      if (bodies.length === 0) throw new Error('no body of the API was read');
      for (const [where, contents] of [
        ...bodies.map((body) => ['a body of the API', body] as const),
        ...askedAgain.map((body) => ['a body of the API asked again', body] as const),
        ...frames.map((frame) => ['a WebSocket frame', frame] as const),
        ...screens.map((screen) => ['a screen', screen] as const),
      ]) {
        for (const secret of forbidden) {
          if (contents.includes(secret)) {
            throw new Error(`${where} holds ${JSON.stringify(secret)}: ${contents}`);
          }
        }
      }
    },
  };
}
