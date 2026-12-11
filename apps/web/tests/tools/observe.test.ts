/**
 * The observer of the organizations' live test (`e2e-live/observe.ts`): a body that a
 * navigation to a new document took from the browser before it was read, or that the
 * page gave up before it came, is no failure of the app, and every failure the observer
 * is there for still fails it.
 */
import { describe, expect, it } from 'vitest';

import {
  observe,
  type ObservedFetch,
  type ObservedPage,
  type ObservedRequest,
  type ObservedResponse,
  type ObservedSocket,
} from '../../e2e-live/observe.ts';

/** What Playwright gave in Chromium for a body read after the page went to a new document. */
const GONE =
  'Error: response.text: Protocol error (Network.getResponseBody): No resource with given identifier found\n' +
  'Response body is not available for a response that was navigated away from. Read response.body() before triggering any navigation.';
/** The same in the failed runs of train 11 and #346. */
const NO_DATA =
  'Error: response.text: Protocol error (Network.getResponseBody): No data found for resource with given identifier\n' +
  'Response body is not available for a response that was navigated away from. Read response.body() before triggering any navigation.';
/** What Playwright tells of a request the page gave up (`AbortController.abort()`). */
const ABORTED = 'net::ERR_ABORTED';
const SECRET = 'Sealed first organization';

/** How the server answers when the observer asks it again, as the page, for a body. */
type Again = { status: number; text: string } | { error: string };

/**
 * A page whose events the test sends, in the order it chooses, and whose own requests
 * (`page.request.get`) are answered with `again` and kept in `asked`.
 */
function fakePage(
  screen = 'Second organization',
  again: Again = { status: 200, text: '{"title":"Second launch draft"}' },
) {
  const listeners = new Map<string, ((value: never) => void)[]>();
  const mainFrame = {};
  const asked: string[] = [];
  const page = {
    on(event: string, listener: (value: never) => void) {
      listeners.set(event, [...(listeners.get(event) ?? []), listener]);
    },
    mainFrame: () => mainFrame,
    locator: () => ({ innerText: () => Promise.resolve(screen) }),
    request: {
      get(url: string): Promise<ObservedFetch> {
        asked.push(url);
        if ('error' in again) return Promise.reject(new Error(again.error));
        return Promise.resolve({
          status: () => again.status,
          text: () => Promise.resolve(again.text),
        });
      },
    },
  } as ObservedPage;
  const emit = (event: string, value?: unknown) => {
    for (const listener of listeners.get(event) ?? []) listener(value as never);
  };
  /** The page asks for a new document and commits to it, before its scripts run. */
  const commit = () => {
    const navigation: ObservedRequest = {
      url: () => 'http://localhost:18514/w/ws',
      method: () => 'GET',
      isNavigationRequest: () => true,
      frame: () => mainFrame,
      failure: () => null,
    };
    emit('request', navigation);
    emit('framenavigated', mainFrame);
  };
  /** The document's `DOMContentLoaded`, which the old observer counted documents by. */
  const loaded = () => {
    emit('domcontentloaded');
  };
  return {
    page,
    asked,
    /**
     * A request of the API, answered with `body`, or failing to be read with `error`;
     * with `failed`, the request then fails so (`requestfailed`) once its response is in.
     */
    request(
      body: { text: string } | { error: string; failed?: string },
      method = 'GET',
    ): () => void {
      const url = 'http://localhost:18514/api/v1/w/ws/appearances/block/b';
      const failed = 'failed' in body ? body.failed : undefined;
      let failure: { errorText: string } | null = null;
      const request: ObservedRequest = {
        url: () => url,
        method: () => method,
        isNavigationRequest: () => false,
        frame: () => mainFrame,
        failure: () => failure,
      };
      emit('request', request);
      const response: ObservedResponse = {
        url: () => url,
        status: () => 200,
        headers: () => ({ 'content-type': 'application/json' }),
        text: () =>
          'text' in body ? Promise.resolve(body.text) : Promise.reject(new Error(body.error)),
        request: () => request,
      };
      return () => {
        emit('response', response);
        if (failed === undefined) return;
        failure = { errorText: failed };
        emit('requestfailed', request);
      };
    },
    commit,
    loaded,
    newDocument: () => {
      commit();
      loaded();
    },
    /** A navigation within the document (`pushState`): no request, no new document. */
    sameDocument: () => {
      emit('framenavigated', mainFrame);
    },
    frame(payload: string) {
      let received: ((frame: { payload: string }) => void) | undefined;
      const socket: ObservedSocket = {
        on: (_event, listener) => (received = listener),
      };
      emit('websocket', socket);
      received?.({ payload });
    },
  };
}

/** Lets every read the observer started settle, as the page goes on only after. */
const settled = () =>
  new Promise((resolve) => {
    setTimeout(resolve, 0);
  });

describe('observe', () => {
  it('passes a body a navigation took before it was read', async () => {
    for (const error of [GONE, NO_DATA]) {
      const fake = fakePage();
      const observation = observe(fake.page);
      fake.newDocument();
      fake.request({ text: '{"title":"Second organization"}' })();
      const answered = fake.request({ error });
      fake.newDocument();
      answered();
      await observation.screen();
      await expect(observation.assertIsolated([SECRET])).resolves.toBeUndefined();
      expect(fake.asked).toEqual([]);
    }
  });

  it('checks again a body the page gave up once its headers were in, in the same document', async () => {
    // The order of run 48811209516: the card's banner asks for its appearance, the
    // headers come, `goBack()` closes the card within the document and the banner aborts
    // the request; Chromium then has no data of it to give. The observer asks for it
    // again, as the page, and checks what the server sends.
    for (const error of [NO_DATA, GONE]) {
      const fake = fakePage();
      const observation = observe(fake.page);
      fake.newDocument();
      fake.request({ text: '{"title":"Second organization"}' })();
      fake.request({ error, failed: ABORTED })();
      fake.sameDocument();
      fake.request({ text: '{"title":"Second launch draft"}' })();
      await observation.screen();
      await expect(observation.assertIsolated([SECRET])).resolves.toBeUndefined();
      expect(fake.asked).toEqual(['http://localhost:18514/api/v1/w/ws/appearances/block/b']);
    }
  });

  it('fails on the forbidden value in the body of a given-up request asked again', async () => {
    const fake = fakePage('Second organization', {
      status: 200,
      text: `{"title":"${SECRET}"}`,
    });
    const observation = observe(fake.page);
    fake.newDocument();
    fake.request({ text: '{}' })();
    fake.request({ error: NO_DATA, failed: ABORTED })();
    await expect(observation.assertIsolated([SECRET])).rejects.toThrow(
      /a body of the API asked again holds "Sealed first organization"/,
    );
  });

  it('fails on a given-up request whose second asking does not answer', async () => {
    for (const again of [
      { status: 404, text: '{"title":"Not found"}' },
      { status: 500, text: '' },
      { error: 'apiRequestContext.get: socket hang up' },
    ]) {
      const fake = fakePage('Second organization', again);
      const observation = observe(fake.page);
      fake.newDocument();
      fake.request({ text: '{}' })();
      fake.request({ error: NO_DATA, failed: ABORTED })();
      await expect(observation.assertIsolated([SECRET])).rejects.toThrow(
        /^unreadable response 200 .*\n.*\n\(given up, and asked again: (404|500|Error: apiRequestContext)/,
      );
    }
  });

  it('fails on a given-up request that is not a GET, without sending it again', async () => {
    const fake = fakePage();
    const observation = observe(fake.page);
    fake.newDocument();
    fake.request({ text: '{}' })();
    fake.request({ error: NO_DATA, failed: ABORTED }, 'PATCH')();
    await expect(observation.assertIsolated([SECRET])).rejects.toThrow(
      /given up, and a PATCH is not sent again/,
    );
    expect(fake.asked).toEqual([]);
  });

  it('fails on a body lost by a request that failed but was not given up', async () => {
    for (const failed of ['net::ERR_INCOMPLETE_CHUNKED_ENCODING', 'net::ERR_CONNECTION_RESET']) {
      const fake = fakePage();
      const observation = observe(fake.page);
      fake.newDocument();
      fake.request({ text: '{}' })();
      fake.request({ error: NO_DATA, failed })();
      await expect(observation.assertIsolated([SECRET])).rejects.toThrow(/unreadable response 200/);
      expect(fake.asked).toEqual([]);
    }
  });

  it('fails on another error of the read of a body the page gave up', async () => {
    const fake = fakePage();
    const observation = observe(fake.page);
    fake.newDocument();
    fake.request({ text: '{}' })();
    fake.request({
      error:
        'Error: response.text: Protocol error (Network.getResponseBody): Target page, context or browser has been closed',
      failed: ABORTED,
    })();
    await expect(observation.assertIsolated([SECRET])).rejects.toThrow(/has been closed/);
    expect(fake.asked).toEqual([]);
  });

  it('fails on a body the browser lost with no new document after its request', async () => {
    const fake = fakePage();
    const observation = observe(fake.page);
    fake.newDocument();
    fake.request({ text: '{}' })();
    fake.request({ error: NO_DATA })();
    await expect(observation.assertIsolated([SECRET])).rejects.toThrow(/unreadable response 200/);
  });

  it('fails on a body lost by a request made in the new document', async () => {
    const fake = fakePage();
    const observation = observe(fake.page);
    fake.newDocument();
    fake.request({ text: '{}' })();
    fake.newDocument();
    fake.request({ error: GONE })();
    await expect(observation.assertIsolated([SECRET])).rejects.toThrow(/unreadable response/);
  });

  it('fails on a body whose read failed before the page left its document', async () => {
    for (const error of [GONE, NO_DATA]) {
      const fake = fakePage();
      const observation = observe(fake.page);
      fake.newDocument();
      fake.request({ text: '{}' })();
      fake.request({ error })();
      await settled();
      fake.newDocument();
      await expect(observation.assertIsolated([SECRET])).rejects.toThrow(/unreadable response 200/);
    }
  });

  it('fails on a body lost by a request the new document made before its DOMContentLoaded', async () => {
    const fake = fakePage();
    const observation = observe(fake.page);
    fake.newDocument();
    fake.request({ text: '{}' })();
    fake.commit();
    const early = fake.request({ error: GONE });
    fake.loaded();
    early();
    await expect(observation.assertIsolated([SECRET])).rejects.toThrow(/unreadable response 200/);
  });

  it('fails on a body lost across a navigation within the document', async () => {
    const fake = fakePage();
    const observation = observe(fake.page);
    fake.newDocument();
    fake.request({ text: '{}' })();
    const answered = fake.request({ error: GONE });
    fake.sameDocument();
    answered();
    await expect(observation.assertIsolated([SECRET])).rejects.toThrow(/unreadable response 200/);
  });

  it('fails on another protocol error of the read, navigation or not', async () => {
    const fake = fakePage();
    const observation = observe(fake.page);
    fake.newDocument();
    fake.request({ text: '{}' })();
    const answered = fake.request({
      error:
        'Error: response.text: Protocol error (Network.getResponseBody): Target page, context or browser has been closed\n' +
        'Response body is not available for a response that was navigated away from. Read response.body() before triggering any navigation.',
    });
    fake.newDocument();
    answered();
    await expect(observation.assertIsolated([SECRET])).rejects.toThrow(/has been closed/);
  });

  it('fails on a body that cannot be read for another reason, navigation or not', async () => {
    const fake = fakePage();
    const observation = observe(fake.page);
    fake.request({ text: '{}' })();
    const answered = fake.request({
      error: 'Error: response.text: Response body is unavailable for redirect responses',
    });
    fake.newDocument();
    answered();
    await expect(observation.assertIsolated([SECRET])).rejects.toThrow(/redirect responses/);
  });

  it('fails when no body was read at all', async () => {
    const fake = fakePage();
    const observation = observe(fake.page);
    const answered = fake.request({ error: GONE });
    fake.newDocument();
    answered();
    fake.request({ error: NO_DATA, failed: ABORTED })();
    await expect(observation.assertIsolated([SECRET])).rejects.toThrow(/no body of the API/);
  });

  it('fails on the forbidden value in a body, a frame or a screen', async () => {
    const leaks: ((fake: ReturnType<typeof fakePage>) => void)[] = [
      (fake) => {
        fake.request({ text: `{"title":"${SECRET}"}` })();
      },
      (fake) => {
        fake.frame(`{"event":"card","title":"${SECRET}"}`);
      },
    ];
    for (const leak of leaks) {
      const fake = fakePage();
      const observation = observe(fake.page);
      fake.request({ text: '{}' })();
      leak(fake);
      await expect(observation.assertIsolated([SECRET])).rejects.toThrow(SECRET);
    }
    const fake = fakePage(`Switch to ${SECRET}`);
    const observation = observe(fake.page);
    fake.request({ text: '{}' })();
    await observation.screen();
    await expect(observation.assertIsolated([SECRET])).rejects.toThrow(/a screen holds/);
  });
});
