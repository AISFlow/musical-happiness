import { expect, type Page, type Request } from '@playwright/test';

export interface NetworkWatchers {
  readonly failedRequests: string[];
  readonly badResponses: string[];
  /**
   * Waits until nothing loads: no request of the page has begun and not ended, and none began
   * or ended in the last `quietMs`. Playwright's own `networkidle` waits half a second after
   * the last request whatever the page shows, and at times never comes on a slow machine when
   * a frame joins the page late (the preview of a trip's passport), though every request ended
   * and the browser calls each frame idle.
   */
  readonly settled: () => Promise<void>;
}

/**
 * Watches what `page` asks for from here on, so before it is sent anywhere. Without `quietMs`
 * the network has settled as soon as nothing is on its way, which may be between a part that
 * has come and the next it goes on to ask for: the smoke run looks on for two seconds after it.
 */
export function attachNetworkWatchers(page: Page, quietMs = 0): NetworkWatchers {
  const failedRequests: string[] = [];
  const badResponses: string[] = [];
  const inflight = new Set<Request>();
  let changedAt = performance.now();
  const ended = (request: Request): void => {
    inflight.delete(request);
    changedAt = performance.now();
  };
  page.on('request', (request) => {
    inflight.add(request);
    changedAt = performance.now();
  });
  page.on('requestfinished', ended);
  page.on('requestfailed', (request) => {
    ended(request);
    failedRequests.push(`${request.url()} (${request.failure()?.errorText ?? 'failed'})`);
  });
  page.on('response', (response) => {
    if (response.status() >= 400) badResponses.push(`${response.status()} ${response.url()}`);
  });
  const loading = (): string[] => {
    if (inflight.size > 0) return [...inflight].map((request) => request.url());
    return performance.now() - changedAt < quietMs ? ['(a request ended just now)'] : [];
  };
  return {
    failedRequests,
    badResponses,
    settled: () => expect.poll(loading, { message: 'still loading', timeout: 15_000 }).toEqual([]),
  };
}
