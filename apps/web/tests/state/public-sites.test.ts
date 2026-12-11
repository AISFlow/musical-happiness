/**
 * Published sites (`/s/{slug}`) in the web app: the route of a site and of its pages,
 * the rules of an address, what the reader asks the server (the reads without cookies,
 * the copy and the workspaces it may go to with the session), a page read that a later
 * one replaced stopped and its slow answer never shown, and the memory backend holding
 * a site to the server's rules (never one of the own space).
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import { PublicSiteReader } from '$lib/api/public-sites.ts';
import { Http } from '$lib/api/http.ts';
import { cloneFailureOf, SiteView } from '$lib/features/public-site/site-view.svelte.ts';
import { isBackendError } from '$lib/state/backend.ts';
import { NO_SITE, siteText, slugFrom, slugProblem } from '$lib/state/public-site.ts';
import { firstKanban } from '$lib/state/workspace-entry.ts';
import type { SitePage, SiteReader, SiteShell } from '$lib/state/site-reader.ts';

import { parseRoute, routePath } from '../../src/app/route-path.ts';
import { serverBackend, setup, SMALL } from './support.ts';

interface Sent {
  url: string;
  method: string;
  credentials: RequestCredentials | undefined;
  body: unknown;
}

/** Answers each request with what `answers` gives for its path, and keeps what was sent. */
function serve(answers: Record<string, { status?: number; body: unknown }>): Sent[] {
  const sent: Sent[] = [];
  vi.stubGlobal('fetch', (url: string, init: RequestInit) => {
    sent.push({
      url,
      method: init.method ?? 'GET',
      credentials: init.credentials,
      body: typeof init.body === 'string' ? JSON.parse(init.body) : undefined,
    });
    const path = new URL(url, 'http://localhost').pathname;
    const answer = answers[path] ?? { status: 404, body: { status: 404, title: 'Not Found' } };
    const status = answer.status ?? 200;
    return Promise.resolve(
      new Response(JSON.stringify(answer.body), {
        status,
        headers: {
          'Content-Type': status >= 400 ? 'application/problem+json' : 'application/json',
        },
      }),
    );
  });
  return sent;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

function reader(): PublicSiteReader {
  return new PublicSiteReader(new Http('', 'omit'), new Http(''), '');
}

describe('the route of a site', () => {
  it('is the site at /s/<slug>, and one of its pages under it', () => {
    expect(parseRoute('/s/team-handbook', '')).toEqual({ kind: 'site', slug: 'team-handbook' });
    expect(parseRoute('/s/team-handbook/p1', '')).toEqual({
      kind: 'site',
      slug: 'team-handbook',
      pageId: 'p1',
    });
    expect(routePath({ kind: 'site', slug: 'team-handbook', pageId: 'p1' }, '')).toBe(
      '/s/team-handbook/p1',
    );
    expect(parseRoute('/s', '').kind).not.toBe('site');
    expect(parseRoute('/s/a/b/c', '').kind).not.toBe('site');
  });
});

describe('the address of a site', () => {
  it('is 4 to 64 small letters, digits and hyphens, not at its ends, and not kept', () => {
    expect(slugProblem('')).toBe('required');
    expect(slugProblem('abc')).toBe('format');
    expect(slugProblem('-abc')).toBe('format');
    expect(slugProblem('abc-')).toBe('format');
    expect(slugProblem('ABCD')).toBe('format');
    expect(slugProblem('a'.repeat(65))).toBe('format');
    expect(slugProblem('well-known')).toBe('reserved');
    expect(slugProblem('admin')).toBe('reserved');
    expect(slugProblem('team-handbook')).toBeUndefined();
    expect(slugProblem('a'.repeat(64))).toBeUndefined();
  });

  it('is made of a title by its ASCII letters and digits', () => {
    expect(slugFrom('Team Handbook 2026!')).toBe('team-handbook-2026');
    expect(slugFrom('Café  au lait')).toBe('cafe-au-lait');
    expect(slugFrom('팀 핸드북')).toBe('');
    expect(slugFrom('x'.repeat(70)).length).toBe(64);
  });
});

describe('the reader of a site', () => {
  it('keeps when the settings of a site last changed, read, and sends it with none of them', async () => {
    const SITE = '/api/v1/w/w1/containers/b1/public-site';
    const settings = {
      slug: '',
      enabled: false,
      siteTitle: '',
      siteDescription: '',
      allowSearch: true,
      allowTemplateClone: false,
      allowIndexing: false,
    };
    const sent = serve({ [SITE]: { body: { ...settings, updatedAt: 1_700_000_000_000 } } });
    const backend = serverBackend('');
    expect((await backend.publicSite('b1')).updatedAt).toBe(1_700_000_000_000);
    await backend.setPublicSite('b1', { ...settings, updatedAt: 1 });
    expect(sent.find(({ method }) => method === 'PUT')?.body).toEqual(settings);
  });

  it('reads and searches without cookies, and copies with the session', async () => {
    const sent = serve({
      '/api/v1/public/sites/handbook': { body: { slug: 'handbook' } },
      '/api/v1/public/sites/handbook/search': { body: [] },
      '/api/v1/public/sites/handbook/clone': {
        status: 201,
        body: { container: { id: 'copy' }, missingFilesCount: 0 },
      },
    });
    const site = reader();
    await site.shell('handbook');
    await site.search('handbook', 'x'.repeat(300));
    expect(await site.clone('handbook', 'w2')).toBe('copy');
    expect(sent.map(({ method, credentials }) => [method, credentials])).toEqual([
      ['GET', 'omit'],
      ['GET', 'omit'],
      ['POST', 'same-origin'],
    ]);
    const searched = new URL(sent[1]?.url ?? '', 'http://localhost');
    expect(searched.searchParams.get('q')).toHaveLength(200);
    expect(sent[2]?.body).toEqual({ workspaceId: 'w2' });
    expect(site.fileUrl('handbook', 'f/1')).toBe('/api/v1/public/sites/handbook/files/f%2F1');
  });

  it('offers the workspaces the reader works in, and nothing to one not signed in', async () => {
    serve({
      '/api/v1/users/me/workspaces': {
        body: [
          { id: 'w1', name: 'Acme', kind: 'shared', role: 'member' },
          { id: 'w2', name: 'Guests', kind: 'shared', role: 'guest' },
          { id: 'w3', name: '', kind: 'personal', role: 'admin' },
        ],
      },
    });
    expect(await reader().targets()).toEqual([
      { id: 'w1', name: 'Acme', kind: 'shared' },
      { id: 'w3', name: '', kind: 'personal' },
    ]);
    serve({
      '/api/v1/users/me/workspaces': { status: 401, body: { status: 401, title: 'Unauthorized' } },
    });
    expect(await reader().targets()).toBeUndefined();
  });
});

const SHELL: SiteShell = {
  slug: 'handbook',
  siteTitle: 'Handbook',
  siteDescription: '',
  icon: '',
  containerKind: 'wiki',
  allowSearch: true,
  allowTemplateClone: false,
  allowIndexing: false,
  pages: [
    { id: 'p2', parentId: 'p1', order: 'a', title: 'Below', icon: '' },
    { id: 'p1', parentId: '', order: 'a', title: 'Top', icon: '' },
  ],
  cards: [],
  cardsComplete: true,
};

describe('the view of a site', () => {
  it('lists the pages as a tree, stops a page read another replaced, and drops its late answer', async () => {
    let answerSlow: (page: { id: string; title: string; icon: string; body: null }) => void = () =>
      undefined;
    const slow = new Promise<{ id: string; title: string; icon: string; body: null }>((resolve) => {
      answerSlow = resolve;
    });
    const signals = new Map<string, AbortSignal | undefined>();
    const fake: SiteReader = {
      shell: () => Promise.resolve(SHELL),
      page: (_, pageId, signal) => {
        signals.set(pageId, signal);
        return pageId === 'p1'
          ? slow
          : Promise.resolve({ id: pageId, title: 'Below', icon: '', body: null });
      },
      search: () => Promise.resolve([]),
      fileUrl: () => '',
      targets: () => Promise.resolve([]),
      clone: () => Promise.resolve(''),
    };
    const view = new SiteView(() => Promise.resolve(fake));
    await view.open('handbook');
    expect(view.status).toBe('ready');
    expect(view.tree.map((node) => [node.page.id, node.children.map((c) => c.page.id)])).toEqual([
      ['p1', ['p2']],
    ]);
    const first = view.openPage('handbook', 'p1');
    await view.openPage('handbook', 'p2');
    expect([signals.get('p1')?.aborted, signals.get('p2')?.aborted]).toEqual([true, false]);
    // A reader that answers all the same is not listened to.
    answerSlow({ id: 'p1', title: 'Top', icon: '', body: null });
    await first;
    expect(view.page?.id).toBe('p2');
  });

  it('says a search failed, not that it found nothing, until one is done', async () => {
    const search = '/api/v1/public/sites/handbook/search';
    serve({ [search]: { status: 503, body: { status: 503, title: 'Service Unavailable' } } });
    const view = new SiteView(() => Promise.resolve(reader()));
    await view.search('handbook', 'guide');
    expect([view.searchFailed, view.hits]).toEqual([true, []]);
    serve({ [search]: { body: [{ id: 'p1', title: 'Guide', snippet: '' }] } });
    await view.search('handbook', 'guide');
    expect([view.searchFailed, view.hits.length]).toEqual([false, 1]);
  });

  it('tells why a copy was not made: sign in, no room, nothing to copy, or else', async () => {
    const why = async (status: number, reason?: string): Promise<string> => {
      serve({
        '/api/v1/public/sites/handbook/clone': { status, body: { status, title: 'No', reason } },
      });
      return new SiteView(() => Promise.resolve(reader()))
        .clone('handbook', 'w1')
        .then(() => 'copied', cloneFailureOf);
    };
    expect(await why(401)).toBe('signedOut');
    expect(await why(401, 'password_sign_in_required')).toBe('signInAgain');
    expect(await why(401, 'sso_required')).toBe('signInAgain');
    expect(await why(507, 'storage_full')).toBe('storageFull');
    expect(await why(404)).toBe('gone');
    expect(await why(500)).toBe('other');
    expect(cloneFailureOf(new Error('offline'))).toBe('other');
  });

  it('shows no other page while a page is read, and tries a reader that failed to load again', async () => {
    let loads = 0;
    let answer: (page: SitePage) => void = () => undefined;
    const fake: SiteReader = {
      shell: () => Promise.resolve(SHELL),
      page: (_, id) =>
        id === 'p1'
          ? Promise.resolve({ id, title: 'Top', icon: '', body: null })
          : new Promise((resolve) => (answer = resolve)),
      search: () => Promise.resolve([]),
      fileUrl: () => '',
      targets: () => Promise.resolve([]),
      clone: () => Promise.resolve(''),
    };
    const view = new SiteView(() =>
      ++loads === 1 ? Promise.reject(new Error('offline')) : Promise.resolve(fake),
    );
    await view.open('handbook');
    expect(view.status).toBe('failed');
    await view.open('handbook');
    expect([view.status, loads]).toEqual(['ready', 2]);
    await view.openPage('handbook', 'p1');
    const below = view.openPage('handbook', 'p2');
    // Every step of the read is taken but the page's answer, which is held.
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect([view.page, view.pageStatus]).toEqual([undefined, 'loading']);
    answer({ id: 'p2', title: 'Below', icon: '', body: null });
    await below;
    expect(view.page?.title).toBe('Below');
  });

  it('says a site that is not there is missing', async () => {
    serve({});
    const view = new SiteView(() => Promise.resolve(reader()));
    await view.open('nothing-here');
    expect(view.status).toBe('missing');
  });
});

describe('a site in the memory backend', () => {
  it('is off until published, and keeps an address to one site', async () => {
    const { backend, world } = setup([
      SMALL,
      { ...SMALL, board: { ...SMALL.board, title: 'Second' } },
    ]);
    const [first, second] = [...world.containers.values()].filter(
      (container) => container.kind === 'board',
    );
    if (!first || !second) throw new Error('the seed has fewer than two boards');
    expect(await backend.publicSite(first.id)).toEqual(NO_SITE);
    const site = { ...NO_SITE, slug: 'our-handbook', enabled: true };
    // Stored as given, with when it was (`updatedAt`), as the server answers.
    expect(await backend.setPublicSite(first.id, site)).toEqual({
      ...site,
      updatedAt: expect.any(Number) as number,
    });
    const taken = await backend.setPublicSite(second.id, site).catch((error: unknown) => error);
    expect(isBackendError(taken) && taken.status === 409 && taken.reason).toBe('slug_taken');
    const kept = await backend
      .setPublicSite(second.id, { ...site, slug: 'admin' })
      .catch((error: unknown) => error);
    expect(isBackendError(kept) && [kept.status, kept.errors[0]?.pointer]).toEqual([400, '/slug']);
  });

  it('is never published for a board of the own space', async () => {
    const { backend } = setup([SMALL]);
    const own = (await backend.workspaces()).find((space) => space.kind === 'personal');
    if (!own) throw new Error('the seed has no own space');
    const { board } = await backend.createBoard(own.id, { title: 'Mine' }, firstKanban([], 'B'));
    expect(await backend.publicSite(board.id)).toEqual(NO_SITE);
    const site = { ...NO_SITE, slug: 'my-notes', enabled: true };
    const refused = await backend.setPublicSite(board.id, site).catch((error: unknown) => error);
    expect(isBackendError(refused) && refused.status).toBe(403);
  });

  it('trims the title and the description, and refuses a control character in either', async () => {
    const { backend, world } = setup([SMALL]);
    const board = [...world.containers.values()].find((container) => container.kind === 'board');
    if (!board) throw new Error('the seed has no board');
    const site = { ...NO_SITE, slug: 'our-handbook', enabled: true, siteTitle: ' Handbook ' };
    expect((await backend.setPublicSite(board.id, site)).siteTitle).toBe('Handbook');
    const broken = { ...site, siteDescription: 'Our handbook.\nUpdated weekly.' };
    const refused = await backend.setPublicSite(board.id, broken).catch((error: unknown) => error);
    expect(isBackendError(refused) && [refused.status, refused.errors[0]?.pointer]).toEqual([
      400,
      '/siteDescription',
    ]);
  });
});

describe('the text of a site', () => {
  it('turns a line break and the spaces around it into one space, as the server keeps it', () => {
    expect(siteText(' Our handbook. \r\n\n Updated weekly.\t\u0007 ')).toBe(
      'Our handbook. Updated weekly.',
    );
    expect(siteText('Two  spaces stay')).toBe('Two  spaces stay');
  });
});
