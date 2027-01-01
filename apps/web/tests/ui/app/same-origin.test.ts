/**
 * The addresses the page itself is sent to, by the router and by what closes what is open first:
 * paths of this site, and none else, whatever an address is made of (CodeQL #421-#424).
 */
import { flushSync } from 'svelte';
import { beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest';

import { isOverlayEntry, loadAnew, overlayOpen } from '$lib/layout/back.svelte.ts';

import { Router } from '../../../src/app/router.svelte.ts';
import { overlay } from '../layout/overlay-host.svelte.ts';

/** Where the browser is sent, in place of the going, which jsdom has none of. */
function sentTo(): string[] {
  const sent: string[] = [];
  const { origin, pathname, search, hash } = location;
  const assign = (address: string): void => void sent.push(`assign ${address}`);
  const replace = (address: string): void => void sent.push(`replace ${address}`);
  vi.stubGlobal('location', { origin, pathname, search, hash, assign, replace });
  onTestFinished(() => void vi.unstubAllGlobals());
  return sent;
}

beforeEach(() => {
  history.replaceState(null, '', '/app/w/t');
});

describe('the page loaded anew at an address', () => {
  it.each([
    ['/', '/'],
    ['/app/w/t?next=1#part', '/app/w/t?next=1#part'],
    ['/s/team%20book/%22%3E%2F..', '/s/team%20book/%22%3E%2F..'],
    ['http://localhost:3000/w/t?r=a%26b', '/w/t?r=a%26b'],
  ])('is %s of this site as it is written', (address, path) => {
    expect(location.origin).toBe('http://localhost:3000');
    const sent = sentTo();
    loadAnew(address);
    loadAnew(address, true);
    expect(sent).toEqual([`assign ${path}`, `replace ${path}`]);
  });

  it('is none elsewhere: the page stays, with what is open', () => {
    const sheet = overlay();
    onTestFinished(() => {
      sheet.destroy();
    });
    sheet.open = true;
    flushSync();
    const sent = sentTo();
    for (const address of [
      'https://evil.example/x',
      '//evil.example/x',
      '/\\evil.example/x',
      '/\t/evil.example/x',
      // Of this site as a whole, and another's by its path alone.
      '/.//evil.example/x',
      'http://localhost:3000//evil.example/x',
      'blob:http://localhost:3000/x',
      'JaVaScRiPt:alert(1)',
      'data:text/html,x',
      'http://[',
    ]) {
      loadAnew(address);
      loadAnew(address, true);
    }
    expect(sent).toEqual([]);
    expect([sheet.open, overlayOpen(), isOverlayEntry(history.state)]).toEqual([true, true, true]);
  });
});

describe('a step the server gives the page for', () => {
  const onLink = { kind: 'shared', boardId: 'b', viewId: 'v', readToken: 'r&1' } as const;

  it('goes between the app and a public link by the address of the route', () => {
    const sent = sentTo();
    const router = new Router('app');
    router.go(onLink);
    router.restart({ workspaceId: 't 1' }, { query: 'next=1' });
    expect(sent).toEqual(['assign /app/shared/b/v?r=r%261', 'assign /app/w/t%201?next=1']);
  });

  it.each(['//evil.example', '/\\evil.example'])('goes nowhere under the base path %s', (base) => {
    const sent = sentTo();
    const router = new Router(base);
    const before = router.route;
    router.go(onLink);
    router.restart({});
    expect(sent).toEqual([]);
    expect(router.route).toBe(before);
  });
});
