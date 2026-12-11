/**
 * Watches what a page is sent and shows (the JSON of the API, the frames of its
 * WebSocket, the screens the test asks for) and fails if any of it holds what belongs
 * to another organization.
 */

/** The parts of Playwright's `Request` the observer reads. */
export interface ObservedRequest {
  url(): string;
}

/** The parts of Playwright's `Response` the observer reads. */
export interface ObservedResponse {
  url(): string;
  status(): number;
  headers(): Record<string, string>;
  text(): Promise<string>;
  request(): ObservedRequest;
}

/** The parts of Playwright's `WebSocket` the observer reads. */
export interface ObservedSocket {
  on(event: 'framereceived', listener: (frame: { payload: string | Buffer }) => void): unknown;
}

/** The parts of Playwright's `Page` the observer reads. */
export interface ObservedPage {
  on(event: 'request', listener: (request: ObservedRequest) => void): unknown;
  on(event: 'response', listener: (response: ObservedResponse) => void): unknown;
  on(event: 'domcontentloaded', listener: () => void): unknown;
  on(event: 'websocket', listener: (socket: ObservedSocket) => void): unknown;
  locator(selector: 'body'): { innerText(): Promise<string> };
}

/** A body of the API as the observer read it, or why it could not. */
type Read =
  { text: string } | { error: unknown; response: ObservedResponse; documentsAtRequest: number };

/**
 * Whether the read failed because the browser no longer had the body: Chromium and
 * WebKit answer `Network.getResponseBody` so for the bodies of a document the page
 * has navigated away from.
 */
function bodyGone(error: unknown): boolean {
  return String(error).includes('Network.getResponseBody');
}

export function observe(page: ObservedPage) {
  // Documents loaded in the page so far; a navigation to a new one drops what the
  // browser kept of the bodies of the last.
  let documents = 0;
  const documentAt = new WeakMap<ObservedRequest, number>();
  const reads: Promise<Read>[] = [];
  const frames: string[] = [];
  const screens: string[] = [];
  page.on('domcontentloaded', () => {
    documents += 1;
  });
  page.on('request', (request) => {
    documentAt.set(request, documents);
  });
  page.on('response', (response) => {
    if (
      !response.url().includes('/api/v1/') ||
      !response.headers()['content-type']?.includes('json')
    ) {
      return;
    }
    const documentsAtRequest = documentAt.get(response.request()) ?? documents;
    reads.push(
      response.text().then(
        (text): Read => ({ text }),
        (error: unknown): Read => ({ error, response, documentsAtRequest }),
      ),
    );
  });
  page.on('websocket', (socket) => {
    socket.on('framereceived', ({ payload }) => {
      frames.push(String(payload));
    });
  });
  return {
    frames,
    async screen() {
      screens.push(await page.locator('body').innerText());
    },
    /**
     * Fails on a forbidden value in any body read, frame or screen; on a body that
     * could not be read but for a navigation to a new document after its request
     * (the browser drops those, and the app is not at fault); and when no body was
     * read at all, which would make the rest true of nothing.
     */
    async assertIsolated(forbidden: string[]) {
      const bodies: string[] = [];
      for (const read of await Promise.all(reads)) {
        if ('text' in read) {
          bodies.push(read.text);
          continue;
        }
        // Classified only now: by the end of the test every navigation it made has
        // loaded its document, whatever order the browser told of the two in.
        if (bodyGone(read.error) && documents > read.documentsAtRequest) continue;
        throw new Error(
          `unreadable response ${read.response.status()} ${read.response.url()}: ${String(read.error)}`,
        );
      }
      if (bodies.length === 0) throw new Error('no body of the API was read');
      for (const [where, contents] of [
        ...bodies.map((body) => ['a body of the API', body] as const),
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
