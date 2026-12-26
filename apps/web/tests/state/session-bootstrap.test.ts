/**
 * Single-RTT session bootstrap (`GET /api/v1/users/me/bootstrap`):
 * - `ServerBackend.bootstrap()` fetches `me`, `workspaces`, `settings`, and
 *   `trashRetentionDays` in 1 request, matches the individual converters,
 *   primes the cached user ID and default retention period, and propagates 401s.
 * - `WorkspaceSession.load()` uses `backend.bootstrap()` when available (active,
 *   suspended, logged-out, leaving, stale-session cancellation) and falls back
 *   to the 4-call path when `backend.bootstrap` is absent.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import { ServerBackend } from '$lib/api/backend.ts';
import type { Schemas } from '$lib/api/convert.ts';
import { Http } from '$lib/api/http.ts';
import { DEFAULT_ACCOUNT_SETTINGS } from '$lib/logic/account-settings.ts';
import {
  BackendError,
  isBackendError,
  sessionOver,
  type Backend,
  type SessionBootstrap,
} from '$lib/state/backend.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

import { serverBackend, setup } from './support.ts';

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const WIRE_ME = {
  id: 'u-boot',
  username: 'ada',
  displayName: 'Ada Lovelace',
  firstName: 'Ada',
  lastName: 'Lovelace',
  latinFirstName: '',
  latinLastName: '',
  customName: '',
  nameShown: 'name',
  title: 'dr',
  credentials: ['phd'],
  isAdmin: true,
  createdAt: 100,
  updatedAt: 200,
  email: 'ada@example.test',
  pendingEmail: 'ada-next@example.test',
  hasPassword: true,
  termsVersion: '2026-04-01',
  termsAcceptedAt: 150,
  privacyVersion: '2026-04-01',
  privacyAcceptedAt: 151,
  ageConfirmedAt: 152,
  processingSuspendedAt: null,
} satisfies Schemas['Me'];

const WIRE_WORKSPACES = [
  {
    id: 'w-personal',
    orgId: 'org-p',
    name: 'Personal',
    role: 'admin',
    kind: 'personal',
    ssoRequired: false,
    passwordRequired: true,
    trashRetentionDays: null,
  },
  {
    id: 'w-team',
    orgId: 'org-t',
    name: 'Research Lab',
    role: 'member',
    kind: 'shared',
    ssoRequired: true,
    passwordRequired: false,
    trashRetentionDays: 14,
    secretAccountingEnabled: true,
  },
] satisfies Schemas['UserWorkspace'][];

const WIRE_SETTINGS = {
  theme: 'dark',
  cardOpen: 'center',
  density: 'compact',
  haptics: false,
  language: 'ko',
  timeZone: 'Asia/Seoul',
  weekStart: 'monday',
  hourCycle: 'h23',
  notifyMentions: false,
  notifyAssignments: false,
  notifyComments: false,
  notifyDue: false,
  notifyAutomations: false,
} satisfies Schemas['UserSettings'];

const WIRE_BOOTSTRAP = {
  me: WIRE_ME,
  workspaces: WIRE_WORKSPACES,
  settings: WIRE_SETTINGS,
  trashRetentionDays: 45,
} satisfies Schemas['UserBootstrap'];

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function serveRoutes(
  routes: Record<string, { status?: number; body: unknown }>,
): { method: string; url: string; body: unknown }[] {
  const sent: { method: string; url: string; body: unknown }[] = [];
  vi.stubGlobal('fetch', (url: string, init: RequestInit) => {
    const method = init.method ?? 'GET';
    const body = typeof init.body === 'string' ? (JSON.parse(init.body) as unknown) : undefined;
    sent.push({ method, url, body });
    const route = routes[`${method} ${url}`];
    if (!route) throw new Error(`unexpected request: ${method} ${url}`);
    const status = route.status ?? 200;
    return Promise.resolve(
      new Response(status === 204 ? null : JSON.stringify(route.body), {
        status,
        headers: {
          'Content-Type': status >= 400 ? 'application/problem+json' : 'application/json',
        },
      }),
    );
  });
  return sent;
}

describe('ServerBackend.bootstrap()', () => {
  it('fetches bootstrap in 1 request with exact converter parity and caches userId and retention', async () => {
    const sent = serveRoutes({
      'GET /base/api/v1/users/me/bootstrap': { body: WIRE_BOOTSTRAP },
      'GET /base/api/v1/users/me': { body: WIRE_ME },
      'GET /base/api/v1/users/me/workspaces': { body: WIRE_WORKSPACES },
      'GET /base/api/v1/users/me/settings': { body: WIRE_SETTINGS },
      'GET /base/api/v1/client-config': { body: { trashRetentionDays: 45 } },
      'POST /base/api/v1/w/w-team/categories': {
        status: 201,
        body: {
          id: 'cat-1',
          name: 'Reading',
          userId: WIRE_ME.id,
          workspaceId: 'w-team',
          type: 'custom',
          sortOrder: 0,
          createdAt: 1,
          updatedAt: 1,
        },
      },
    });

    const http = new Http('/base');
    const backend = new ServerBackend('/base', http);
    const boot = await backend.bootstrap();

    expect(sent.map((one) => `${one.method} ${one.url}`)).toEqual([
      'GET /base/api/v1/users/me/bootstrap',
    ]);
    expect(http.account()).toBe(WIRE_ME.id);

    // Primed userId avoids GET /users/me on currentUserId() callers (e.g., createCategory).
    await backend.createCategory('w-team', { name: 'Reading' });
    // Primed trashRetentionDays avoids GET /client-config on follow-up callers.
    expect(await backend.trashRetentionDays()).toBe(45);
    expect(sent.map((one) => `${one.method} ${one.url}`)).toEqual([
      'GET /base/api/v1/users/me/bootstrap',
      'POST /base/api/v1/w/w-team/categories',
    ]);
    expect(sent[1]?.body).toEqual({
      name: 'Reading',
      userId: WIRE_ME.id,
      workspaceId: 'w-team',
    });

    // Exact conversion parity against the 4 individual endpoints on a fresh backend.
    const individual = serverBackend('/base');
    const [me, workspaces, settings, retention] = await Promise.all([
      individual.me(),
      individual.workspaces(),
      individual.settings(),
      individual.trashRetentionDays(),
    ]);
    expect(boot).toEqual({ me, workspaces, settings, trashRetentionDays: retention });
  });

  it('clears cached retention on invalidateConfig and signOut, and ignores stale in-flight bootstrap writes', async () => {
    const inflight = deferred<Response>();
    const asked: string[] = [];

    vi.stubGlobal('fetch', (url: string, init: RequestInit) => {
      const key = `${init.method ?? 'GET'} ${url}`;
      asked.push(key);
      if (key === 'GET /api/v1/users/me/bootstrap') return inflight.promise;
      if (key === 'POST /api/v1/logout')
        return Promise.resolve(new Response(null, { status: 204 }));
      if (key === 'GET /api/v1/client-config') {
        return Promise.resolve(Response.json({ trashRetentionDays: 60 }));
      }
      throw new Error(`unexpected ${key}`);
    });

    const http = new Http('');
    const backend = new ServerBackend('', http);
    const staleBoot = backend.bootstrap();
    await backend.signOut();
    // Stale pre-signOut bootstrap resolves late: must NOT poison userId or retention cache.
    inflight.resolve(Response.json(WIRE_BOOTSTRAP));
    await staleBoot;

    expect(http.account()).toBeUndefined();
    expect(await backend.trashRetentionDays()).toBe(60);
    expect(asked).toEqual([
      'GET /api/v1/users/me/bootstrap',
      'POST /api/v1/logout',
      'GET /api/v1/client-config',
    ]);

    // After a fresh bootstrap primes 45, invalidateConfig forces the next read to hit client-config.
    const secondSent = serveRoutes({
      'GET /api/v1/users/me/bootstrap': { body: WIRE_BOOTSTRAP },
      'GET /api/v1/client-config': { body: { trashRetentionDays: 90 } },
    });
    await backend.bootstrap();
    expect(await backend.trashRetentionDays()).toBe(45);
    backend.invalidateConfig();
    expect(await backend.trashRetentionDays()).toBe(90);
    expect(secondSent.map((one) => `${one.method} ${one.url}`)).toEqual([
      'GET /api/v1/users/me/bootstrap',
      'GET /api/v1/client-config',
    ]);
  });

  it('asks the server for the policy anew where it is to be fresh, and keeps that for the next', async () => {
    const answers = [
      { termsUrl: '/terms', termsVersion: '', privacyVersion: '' },
      { termsUrl: '/terms', termsVersion: '', privacyVersion: '2026-12' },
    ];
    let asked = 0;
    vi.stubGlobal('fetch', () => {
      const answer = answers[asked];
      asked += 1;
      return answer
        ? Promise.resolve(Response.json(answer))
        : Promise.reject(new TypeError('Failed to fetch'));
    });
    const backend = serverBackend('');
    const before = { terms: '/terms', termsVersion: '', privacyVersion: '' };
    const after = { ...before, privacyVersion: '2026-12' };
    expect(await backend.legalPolicy()).toEqual(before);
    expect(await backend.legalPolicy()).toEqual(before);
    expect(asked).toBe(1);
    // An operator published a version meanwhile.
    expect(await backend.legalPolicy({ fresh: true })).toEqual(after);
    expect(await backend.legalPolicy()).toEqual(after);
    expect(asked).toBe(2);
    await expect(backend.legalPolicy({ fresh: true })).rejects.toBeInstanceOf(Error);
  });

  it('keeps a fresh reading of the settings when one begun before it fails after it', async () => {
    const late = deferred<Response>();
    let asked = 0;
    vi.stubGlobal('fetch', () => {
      asked += 1;
      return asked === 1
        ? late.promise
        : Promise.resolve(Response.json({ termsVersion: '2026-12', privacyVersion: '' }));
    });
    const backend = serverBackend('');
    const slow = backend.legalPolicy();
    const fresh = { termsVersion: '2026-12', privacyVersion: '' };
    expect(await backend.legalPolicy({ fresh: true })).toEqual(fresh);
    late.resolve(Response.json({ detail: 'no' }, { status: 400 }));
    await expect(slow).rejects.toBeInstanceOf(Error);
    expect(await backend.legalPolicy()).toEqual(fresh);
    expect(asked).toBe(2);
  });

  it('does not poison userId or retention when bootstrap()/me()/reconsent() starts during in-flight POST /api/v1/login', async () => {
    const loginRes = deferred<Response>();
    const bootRes = deferred<Response>();
    const meRes = deferred<Response>();
    const consentRes = deferred<Response>();
    const asked: string[] = [];

    vi.stubGlobal('fetch', (url: string, init: RequestInit) => {
      const key = `${init.method ?? 'GET'} ${url}`;
      asked.push(key);
      if (key === 'POST /api/v1/login') return loginRes.promise;
      if (key === 'GET /api/v1/users/me/bootstrap') return bootRes.promise;
      if (key === 'GET /api/v1/users/me') return meRes.promise;
      if (key === 'POST /api/v1/users/me/consent') return consentRes.promise;
      if (key === 'GET /api/v1/client-config') {
        return Promise.resolve(Response.json({ trashRetentionDays: 60 }));
      }
      throw new Error(`unexpected ${key}`);
    });

    const http = new Http('');
    const backend = new ServerBackend('', http);
    const signingIn = backend.signIn('bob@example.test', 'secret');
    // Concurrent reads start while POST /login is in flight (after pre-request clear, under old cookie).
    const inflightBoot = backend.bootstrap();
    const inflightMe = backend.me();
    const inflightConsent = backend.reconsent({
      acceptedTerms: true,
      acceptedPrivacy: true,
      confirmedAge: true,
    });

    loginRes.resolve(new Response(null, { status: 204 }));
    await signingIn;

    bootRes.resolve(Response.json(WIRE_BOOTSTRAP));
    meRes.resolve(Response.json(WIRE_ME));
    consentRes.resolve(Response.json(WIRE_ME));
    await Promise.all([inflightBoot, inflightMe, inflightConsent]);

    expect(http.account()).toBeUndefined();
    expect(await backend.trashRetentionDays()).toBe(60);
    expect(asked).toEqual([
      'POST /api/v1/login',
      'GET /api/v1/users/me/bootstrap',
      'GET /api/v1/users/me',
      'POST /api/v1/users/me/consent',
      'GET /api/v1/client-config',
    ]);
  });

  it('invalidates cached userId and retention across finishHeldSignIn and requestDeletion', async () => {
    for (const flow of ['held', 'delete'] as const) {
      const authRes = deferred<Response>();
      const bootRes = deferred<Response>();

      vi.stubGlobal('fetch', (url: string, init: RequestInit) => {
        const key = `${init.method ?? 'GET'} ${url}`;
        if (key === 'POST /api/v1/auth/oidc/held/sign-in?org=org-1') return authRes.promise;
        if (key === 'POST /api/v1/users/me/deletion') return authRes.promise;
        if (key === 'GET /api/v1/users/me/bootstrap') return bootRes.promise;
        if (key === 'GET /api/v1/client-config') {
          return Promise.resolve(Response.json({ trashRetentionDays: 60 }));
        }
        throw new Error(`unexpected ${key}`);
      });

      const http = new Http('');
      const backend = new ServerBackend('', http);
      const auth =
        flow === 'held'
          ? backend.finishHeldSignIn('org-1')
          : backend.requestDeletion('ada', 'secret');
      const inflightBoot = backend.bootstrap();

      authRes.resolve(
        flow === 'held'
          ? new Response(null, { status: 204 })
          : Response.json({ deleteAfter: 1770000000000 }),
      );
      await auth;

      bootRes.resolve(Response.json(WIRE_BOOTSTRAP));
      await inflightBoot;

      expect(http.account()).toBeUndefined();
      expect(await backend.trashRetentionDays()).toBe(60);
    }
  });

  it('does not poison userId or retention when bootstrap()/me() starts during in-flight POST /api/v1/logout', async () => {
    for (const outcome of ['ok', 'error'] as const) {
      const logoutRes = deferred<Response>();
      const bootRes = deferred<Response>();
      const meRes = deferred<Response>();
      const asked: string[] = [];

      vi.stubGlobal('fetch', (url: string, init: RequestInit) => {
        const key = `${init.method ?? 'GET'} ${url}`;
        asked.push(key);
        if (key === 'POST /api/v1/logout') return logoutRes.promise;
        if (key === 'GET /api/v1/users/me/bootstrap') return bootRes.promise;
        if (key === 'GET /api/v1/users/me') return meRes.promise;
        if (key === 'GET /api/v1/client-config') {
          return Promise.resolve(Response.json({ trashRetentionDays: 60 }));
        }
        throw new Error(`unexpected ${key}`);
      });

      const http = new Http('');
      const backend = new ServerBackend('', http);
      const signingOut = backend.signOut();
      // Concurrent reads start while POST /logout is in flight (under the outgoing cookie).
      const inflightBoot = backend.bootstrap();
      const inflightMe = backend.me();

      if (outcome === 'ok') {
        logoutRes.resolve(new Response(null, { status: 204 }));
        await signingOut;
      } else {
        logoutRes.resolve(
          new Response(JSON.stringify({ status: 500, detail: 'logout failed' }), {
            status: 500,
            headers: { 'Content-Type': 'application/problem+json' },
          }),
        );
        const err = await signingOut.catch((error: unknown) => error);
        expect(isBackendError(err) && err.status === 500).toBe(true);
      }

      bootRes.resolve(Response.json(WIRE_BOOTSTRAP));
      meRes.resolve(Response.json(WIRE_ME));
      await Promise.all([inflightBoot, inflightMe]);

      expect(http.account()).toBeUndefined();
      expect(await backend.trashRetentionDays()).toBe(60);
      expect(asked).toEqual([
        'POST /api/v1/logout',
        'GET /api/v1/users/me/bootstrap',
        'GET /api/v1/users/me',
        'GET /api/v1/client-config',
      ]);
    }
  });

  it('propagates 401 unauthorized and leaving errors cleanly without extra calls', async () => {
    for (const [reason, expectedSessionOver] of [
      [undefined, 'signedOut'],
      ['account_deletion_pending', 'leaving'],
    ] as const) {
      const sent = serveRoutes({
        'GET /api/v1/users/me/bootstrap': {
          status: 401,
          body: {
            type: '/problems/unauthorized',
            title: 'Unauthorized',
            status: 401,
            detail: reason ? 'account deletion pending' : 'no valid session',
            ...(reason ? { reason } : {}),
          },
        },
      });
      const http = new Http('');
      const backend = new ServerBackend('', http);
      const err = await backend.bootstrap().catch((error: unknown) => error);
      expect(isBackendError(err) && err.status === 401 && err.reason === reason).toBe(true);
      expect(sessionOver(err)).toBe(expectedSessionOver);
      expect(http.account()).toBeUndefined();
      expect(sent).toHaveLength(1);
    }
  });
});

describe('WorkspaceSession.load() bootstrap path', () => {
  it('uses backend.bootstrap() in 1 call for active users without calling legacy boot methods', async () => {
    const { backend, world } = setup();
    const expectedMe = await backend.me();
    const expectedWorkspaces = await backend.workspaces();
    const expectedSettings = { ...DEFAULT_ACCOUNT_SETTINGS, theme: 'dark' as const };

    const bootFn = vi.fn(async (): Promise<SessionBootstrap> => ({
      me: expectedMe,
      workspaces: expectedWorkspaces,
      settings: expectedSettings,
      trashRetentionDays: 45,
    }));
    Object.assign(backend, { bootstrap: bootFn });

    const meSpy = vi.spyOn(backend, 'me');
    const wsSpy = vi.spyOn(backend, 'workspaces');
    const settingsSpy = vi.spyOn(backend, 'settings');
    const retentionSpy = vi.spyOn(backend, 'trashRetentionDays');
    const watchSpy = vi.spyOn(backend, 'watchSelf');

    const workspace = new Workspace({ backend, locale: () => 'en' });
    await workspace.load();

    expect(bootFn).toHaveBeenCalledTimes(1);
    expect(meSpy).not.toHaveBeenCalled();
    expect(wsSpy).not.toHaveBeenCalled();
    expect(settingsSpy).not.toHaveBeenCalled();
    expect(retentionSpy).not.toHaveBeenCalled();
    expect(watchSpy).toHaveBeenCalledTimes(1);
    expect(workspace.status).toBe('ready');
    expect(workspace.me).toEqual(expectedMe);
    expect(workspace.workspaces).toEqual(expectedWorkspaces);
    expect(workspace.settings.theme).toBe('dark');
    expect(workspace.defaultTrashRetentionDays).toBe(45);
    expect(workspace.info?.id).toBe(world.workspace.id);
    workspace.close();
  });

  it('normalizes suspended bootstrap responses to empty workspaces and default settings in 1 call', async () => {
    const { backend } = setup();
    const baseMe = await backend.me();
    const baseWorkspaces = await backend.workspaces();
    const bootFn = vi.fn(async (): Promise<SessionBootstrap> => ({
      me: { ...baseMe, processingSuspendedAt: 1770000000000 },
      workspaces: baseWorkspaces,
      settings: { ...DEFAULT_ACCOUNT_SETTINGS, theme: 'dark' },
      trashRetentionDays: 60,
    }));
    Object.assign(backend, { bootstrap: bootFn });

    const meSpy = vi.spyOn(backend, 'me');
    const wsSpy = vi.spyOn(backend, 'workspaces');
    const settingsSpy = vi.spyOn(backend, 'settings');
    const retentionSpy = vi.spyOn(backend, 'trashRetentionDays');
    const watchSpy = vi.spyOn(backend, 'watchSelf');

    const workspace = new Workspace({ backend, locale: () => 'en' });
    await workspace.load();

    expect(bootFn).toHaveBeenCalledTimes(1);
    expect(meSpy).not.toHaveBeenCalled();
    expect(wsSpy).not.toHaveBeenCalled();
    expect(settingsSpy).not.toHaveBeenCalled();
    expect(retentionSpy).not.toHaveBeenCalled();
    expect(watchSpy).not.toHaveBeenCalled();
    expect(workspace.status).toBe('ready');
    expect(workspace.me?.processingSuspendedAt).toBe(1770000000000);
    expect(workspace.workspaces).toEqual([]);
    expect(workspace.settings).toEqual(DEFAULT_ACCOUNT_SETTINGS);
    expect(workspace.defaultTrashRetentionDays).toBe(60);
    workspace.close();
  });

  it('transitions cleanly to signedOut and leaving on 401 with zero legacy boot calls', async () => {
    for (const [reason, expectedStatus] of [
      [undefined, 'signedOut'],
      ['account_deletion_pending', 'leaving'],
    ] as const) {
      const { backend } = setup();
      const bootFn = vi.fn(async (): Promise<SessionBootstrap> => {
        throw new BackendError(401, reason ? { reason } : undefined);
      });
      Object.assign(backend, { bootstrap: bootFn });

      const meSpy = vi.spyOn(backend, 'me');
      const wsSpy = vi.spyOn(backend, 'workspaces');
      const settingsSpy = vi.spyOn(backend, 'settings');
      const retentionSpy = vi.spyOn(backend, 'trashRetentionDays');
      const watchSpy = vi.spyOn(backend, 'watchSelf');

      const workspace = new Workspace({ backend, locale: () => 'en' });
      await workspace.load();

      expect(bootFn).toHaveBeenCalledTimes(1);
      expect(meSpy).not.toHaveBeenCalled();
      expect(wsSpy).not.toHaveBeenCalled();
      expect(settingsSpy).not.toHaveBeenCalled();
      expect(retentionSpy).not.toHaveBeenCalled();
      expect(watchSpy).not.toHaveBeenCalled();
      expect(workspace.status).toBe(expectedStatus);
      expect(workspace.problems).toEqual([]);
      workspace.close();
    }
  });

  it('cancels stale bootstrap completions across close() and overlapping load()', async () => {
    const { backend } = setup();
    const expectedMe = await backend.me();
    const expectedWorkspaces = await backend.workspaces();
    const first = deferred<SessionBootstrap>();
    const second = deferred<SessionBootstrap>();
    const third = deferred<SessionBootstrap>();
    const bootFn = vi
      .fn<NonNullable<Backend['bootstrap']>>()
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise)
      .mockReturnValueOnce(third.promise);
    Object.assign(backend, { bootstrap: bootFn });
    const watchSpy = vi.spyOn(backend, 'watchSelf');

    const workspace = new Workspace({ backend, locale: () => 'en' });
    // 1. close() while bootstrap is in flight discards the resolution.
    const aborted = workspace.load();
    workspace.close();
    first.resolve({
      me: expectedMe,
      workspaces: expectedWorkspaces,
      settings: DEFAULT_ACCOUNT_SETTINGS,
      trashRetentionDays: 77,
    });
    await aborted;
    expect(workspace.me).toBeUndefined();
    expect(workspace.defaultTrashRetentionDays).toBe(30);
    expect(watchSpy).not.toHaveBeenCalled();

    // 2. Replacement load() supersedes earlier in-flight bootstrap (including late failure).
    const older = workspace.load();
    const newer = workspace.load();
    third.resolve({
      me: expectedMe,
      workspaces: expectedWorkspaces,
      settings: { ...DEFAULT_ACCOUNT_SETTINGS, density: 'compact' },
      trashRetentionDays: 14,
    });
    await newer;
    second.reject(new BackendError(500, { detail: 'late failure' }));
    await older;

    expect(workspace.status).toBe('ready');
    expect(workspace.settings.density).toBe('compact');
    expect(workspace.defaultTrashRetentionDays).toBe(14);
    expect(workspace.problems).toEqual([]);
    expect(watchSpy).toHaveBeenCalledTimes(1);
    workspace.close();
  });

  it('falls back to the 4-call path when backend.bootstrap is absent', async () => {
    const { backend } = setup();
    expect('bootstrap' in backend).toBe(false);
    const meSpy = vi.spyOn(backend, 'me');
    const wsSpy = vi.spyOn(backend, 'workspaces');
    const settingsSpy = vi.spyOn(backend, 'settings');
    const retentionSpy = vi.spyOn(backend, 'trashRetentionDays');

    const workspace = new Workspace({ backend, locale: () => 'en' });
    await workspace.load();

    expect(workspace.status).toBe('ready');
    expect(meSpy).toHaveBeenCalledTimes(1);
    expect(wsSpy).toHaveBeenCalledTimes(1);
    expect(settingsSpy).toHaveBeenCalledTimes(1);
    expect(retentionSpy).toHaveBeenCalledTimes(1);
    workspace.close();
  });
});
