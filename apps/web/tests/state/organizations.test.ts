/**
 * The organization's administration against a stand-in for `fetch`: which
 * organization the reader administers, what each change sends, and what the
 * organization screen makes of a refusal, and of its members, read a page at a time.
 */
import { flushSync } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { Http } from '$lib/api/http.ts';
import { ServerOrganizations } from '$lib/api/organizations.ts';
import { OrgAdmin, refusalOf } from '$lib/state/org-admin.svelte.ts';
import { BackendError } from '$lib/state/backend.ts';

import { held } from '../support/held.ts';
import { watched } from './watched.svelte.ts';

interface Sent {
  url: string;
  method: string;
  body: unknown;
}

/** What the server answers with: JSON, a problem where it refuses, nothing with 204. */
const answerOf = (body: unknown, status = 200): Response =>
  new Response(status === 204 ? null : JSON.stringify(body), {
    status,
    headers: { 'Content-Type': status >= 400 ? 'application/problem+json' : 'application/json' },
  });

/** Answers each request by its address, and keeps what was sent. */
function serve(answers: Record<string, { status?: number; body?: unknown }>): Sent[] {
  const sent: Sent[] = [];
  vi.stubGlobal('fetch', (url: string, init: RequestInit) => {
    const method = init.method ?? 'GET';
    sent.push({
      url,
      method,
      body: typeof init.body === 'string' ? JSON.parse(init.body) : undefined,
    });
    const answer = answers[`${method} ${url.split('?')[0]}`] ?? { status: 404, body: {} };
    return Promise.resolve(answerOf(answer.body ?? {}, answer.status));
  });
  return sent;
}

const organizations = (): ServerOrganizations => new ServerOrganizations(new Http(''));

const ADA = { userId: 'u1', username: 'ada', displayName: 'Ada', role: 'admin' };
const BEA = { userId: 'u2', username: 'bea', displayName: 'Bea', role: 'member' };

/** A page of the roster, and the cursor of the next. */
const rosterPage = (members: unknown[], nextCursor: string | null = null): Response =>
  answerOf({ members, nextCursor });

/**
 * The organization `o`, whose roster answers as `members` says, by the address asked for; a
 * change is taken, and every other list is empty. `asked` has each address, in order.
 */
function serveRoster(members: (url: URL) => Response | Promise<Response>): {
  asked: string[];
} {
  const asked: string[] = [];
  vi.stubGlobal('fetch', (address: string, init?: RequestInit) => {
    asked.push(address);
    const url = new URL(address, 'http://localhost');
    if ((init?.method ?? 'GET') !== 'GET') return Promise.resolve(answerOf(null, 204));
    if (url.pathname.endsWith('/org/o/members')) return Promise.resolve(members(url));
    const own = url.pathname.endsWith('/org/o');
    return Promise.resolve(answerOf(own ? { id: 'o', name: 'Acme', publicLinks: true } : []));
  });
  return { asked };
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('the organization on the server', () => {
  it('finds the organization the reader administers in a single request, without probing /org/{id}', async () => {
    const sent = serve({
      'GET /api/v1/users/me/organizations': {
        body: [
          { id: 'o1', name: 'One', role: 'member' },
          { id: 'o2', name: 'Two', role: 'admin' },
        ],
      },
    });
    const listed = [
      { id: 'w1', title: '', orgId: 'o1', role: 'member' },
      { id: 'w2', title: '', orgId: 'o2', role: 'admin' },
    ] as const;
    expect(await organizations().administered(listed)).toBe('o2');
    expect(sent.map((one) => one.url)).toEqual(['/api/v1/users/me/organizations']);

    serve({
      'GET /api/v1/users/me/organizations': {
        body: [{ id: 'o1', name: 'One', role: 'member' }],
      },
    });
    expect(await organizations().administered(listed.slice(0, 1))).toBeUndefined();
  });

  it('skips the request completely when only personal workspaces exist', async () => {
    const sent = serve({});
    const onlyPersonal = [
      { id: 'own', title: '', orgId: 'mine', kind: 'personal', role: 'admin' },
    ] as const;
    expect(await organizations().administered(onlyPersonal)).toBeUndefined();
    expect(sent).toEqual([]);

    const withShared = [
      { id: 'w1', title: '', orgId: 'o1', kind: 'shared', role: 'member' },
      ...onlyPersonal,
    ] as const;
    const sharedSent = serve({
      'GET /api/v1/users/me/organizations': {
        body: [{ id: 'o1', name: 'One', role: 'member' }],
      },
    });
    expect(await organizations().administered(withShared)).toBeUndefined();
    expect(sharedSent.map((one) => one.url)).toEqual(['/api/v1/users/me/organizations']);
  });

  it('passes over an organization the session does not open, for the next it administers', async () => {
    const mine = [
      { id: 'w1', title: '', orgId: 'o1', role: 'admin', ssoRequired: true },
      { id: 'w2', title: '', orgId: 'o2', role: 'admin' },
    ] as const;
    serve({
      'GET /api/v1/users/me/organizations': {
        body: [
          { id: 'o1', name: 'One', role: 'admin' },
          { id: 'o2', name: 'Two', role: 'admin' },
        ],
      },
    });
    expect(await organizations().administered(mine)).toBe('o2');

    const onlyClosedSent = serve({});
    expect(await organizations().administered(mine.slice(0, 1))).toBeUndefined();
    expect(onlyClosedSent).toEqual([]);

    // A session that is over is no organization passed over: it is told.
    serve({ 'GET /api/v1/users/me/organizations': { status: 401, body: { status: 401 } } });
    await expect(organizations().administered(mine)).rejects.toMatchObject({ status: 401 });
  });

  it('sends each change to its route', async () => {
    const sent = serve({
      'POST /api/v1/org/o/workspaces': { status: 201, body: {} },
      'PATCH /api/v1/org/o/workspaces/w': { body: {} },
      'POST /api/v1/org/o/workspaces/w/join': { body: {} },
      'PUT /api/v1/org/o/members/u/role': { status: 204 },
      'DELETE /api/v1/org/o/members/u': { status: 204 },
      'PATCH /api/v1/org/o': { body: {} },
      'GET /api/v1/w/w/audit': { body: [] },
    });
    const api = organizations();
    await api.createWorkspace('o', 'Design');
    await api.renameWorkspace('o', 'w', 'Product');
    await api.joinWorkspace('o', 'w');
    await api.setRole('o', 'u', 'member');
    await api.removeMember('o', 'u');
    await api.changeOrganization('o', { publicLinks: false });
    await api.workspaceRecords('w');
    expect(sent.map(({ method, url, body }) => [method, url, body])).toEqual([
      ['POST', '/api/v1/org/o/workspaces', { name: 'Design' }],
      ['PATCH', '/api/v1/org/o/workspaces/w', { name: 'Product' }],
      ['POST', '/api/v1/org/o/workspaces/w/join', undefined],
      ['PUT', '/api/v1/org/o/members/u/role', { role: 'member' }],
      ['DELETE', '/api/v1/org/o/members/u', undefined],
      ['PATCH', '/api/v1/org/o', { publicLinks: false }],
      ['GET', '/api/v1/w/w/audit?page=0&perPage=200', undefined],
    ]);
  });
});

describe('the organization screen', () => {
  it('names the refusals it tells apart', () => {
    const refused = (status: 404 | 409, reason?: string): BackendError =>
      new BackendError(status, reason ? { reason } : {});
    expect(refusalOf(refused(409, 'workspace_name_taken'))).toBe('name_taken');
    expect(refusalOf(refused(409, 'default_workspace'))).toBe('default_workspace');
    expect(refusalOf(refused(409, 'last_org_admin'))).toBe('last_org_admin');
    expect(refusalOf(refused(409, 'cannot_remove_self'))).toBe('cannot_remove_self');
    expect(refusalOf(refused(409, 'last_instance_admin'))).toBe('last_instance_admin');
    expect(refusalOf(refused(409, 'sole_org_admin'))).toBe('sole_org_admin');
    expect(refusalOf(refused(409, 'alone_in_organization'))).toBe('alone_in_organization');
    expect(refusalOf(refused(404))).toBe('not_found');
    expect(refusalOf(new Error('no'))).toBe('failed');
  });

  it('removes a member, reports 409 refusals, and reloads members on 404', async () => {
    const empty = { body: [] };
    const members = [{ userId: 'u1', username: 'ada', displayName: 'Ada', role: 'admin' }];
    serve({
      'GET /api/v1/org/o': { body: { id: 'o', name: 'Acme', publicLinks: true } },
      'GET /api/v1/org/o/workspaces': empty,
      'GET /api/v1/org/o/members': { body: { members, nextCursor: null } },
      'GET /api/v1/org/o/audit': empty,
      'DELETE /api/v1/org/o/members/u2': { status: 204 },
      'DELETE /api/v1/org/o/members/u1': {
        status: 409,
        body: { status: 409, reason: 'cannot_remove_self' },
      },
      'DELETE /api/v1/org/o/members/gone': { status: 404, body: { status: 404 } },
    });
    const evictOrg = vi.fn();
    const admin = new OrgAdmin(organizations(), 'o', { report: vi.fn(), evictOrg });
    await admin.load();
    expect(await admin.removeMember('u2')).toBe(true);
    expect(admin.refusal).toBeUndefined();
    expect(evictOrg).toHaveBeenCalledExactlyOnceWith('o');

    expect(await admin.removeMember('u1')).toBe(false);
    expect(admin.refusal).toBe('cannot_remove_self');

    expect(await admin.removeMember('gone')).toBe(false);
    expect(admin.refusal).toBe('not_found');
    expect(admin.members).toHaveLength(1);
  });

  it('keeps a refusal to tell, and reads the lists again', async () => {
    const empty = { body: [] };
    serve({
      'GET /api/v1/org/o': { body: { id: 'o', name: 'Acme', publicLinks: true } },
      'GET /api/v1/org/o/workspaces': empty,
      'GET /api/v1/org/o/members': { body: { members: [], nextCursor: null } },
      'GET /api/v1/org/o/audit': empty,
      'POST /api/v1/org/o/workspaces': {
        status: 409,
        body: { status: 409, reason: 'workspace_name_taken' },
      },
    });
    const admin = new OrgAdmin(organizations(), 'o');
    await admin.load();
    expect(admin.status).toBe('ready');
    expect(await admin.createWorkspace('Taken')).toBe(false);
    expect(admin.refusal).toBe('name_taken');
    expect(admin.organization?.name).toBe('Acme');
  });

  it('asks for single sign-on where the organization takes no other session, at once or after a change', async () => {
    const closed = { status: 401, body: { status: 401, reason: 'sso_required', orgId: 'o' } };
    const answers: Record<string, { status?: number; body?: unknown }> = {
      'GET /api/v1/org/o': closed,
      'GET /api/v1/org/o/workspaces': closed,
      'GET /api/v1/org/o/members': closed,
      'GET /api/v1/org/o/audit': closed,
    };
    serve(answers);
    const admin = new OrgAdmin(organizations(), 'o');
    await admin.load();
    expect(admin.status).toBe('sso');

    // Closed while the screen was open: the change is refused, and the screen says why.
    const empty = { body: [] };
    serve({
      'GET /api/v1/org/o': { body: { id: 'o', name: 'Acme', publicLinks: true } },
      'GET /api/v1/org/o/workspaces': empty,
      'GET /api/v1/org/o/members': { body: { members: [], nextCursor: null } },
      'GET /api/v1/org/o/audit': empty,
    });
    const open = new OrgAdmin(organizations(), 'o');
    await open.load();
    expect(open.status).toBe('ready');
    serve({ ...answers, 'PATCH /api/v1/org/o': closed });
    expect(await open.setPublicLinks(false)).toBe(false);
    expect(open.status).toBe('sso');
  });

  it('passes on a session that ended with a change, and not one the organization closed', async () => {
    const ended = { status: 401, body: { status: 401, reason: 'unauthorized' } };
    serve({
      'GET /api/v1/org/o': ended,
      'GET /api/v1/org/o/workspaces': ended,
      'GET /api/v1/org/o/members': ended,
      'GET /api/v1/org/o/audit': ended,
    });
    const signedOut = vi.fn();
    const admin = new OrgAdmin(organizations(), 'o', { report: signedOut });
    await admin.load();
    expect(admin.status).toBe('failed');
    expect(signedOut).toHaveBeenCalledExactlyOnceWith('load', expect.any(BackendError));

    const closed = { status: 401, body: { status: 401, reason: 'sso_required', orgId: 'o' } };
    serve({
      'GET /api/v1/org/o': closed,
      'GET /api/v1/org/o/workspaces': closed,
      'GET /api/v1/org/o/members': closed,
      'GET /api/v1/org/o/audit': closed,
    });
    const notice = vi.fn();
    const walled = new OrgAdmin(organizations(), 'o', { report: notice });
    await walled.load();
    expect(walled.status).toBe('sso');
    expect(notice).not.toHaveBeenCalled();
  });

  it('is missing for whoever does not administer the organization', async () => {
    serve({});
    const admin = new OrgAdmin(organizations(), 'o');
    await admin.load();
    expect(admin.status).toBe('missing');
  });

  it('guards load/reloadRecords and usage against out-of-order responses', async () => {
    let resolveLoadRecords!: (value: Response) => void;
    let resolveReloadRecords!: (value: Response) => void;
    let resolveUsage1!: (value: Response) => void;
    let resolveUsage2!: (value: Response) => void;
    let auditCalls = 0;
    let usageCalls = 0;
    const jsonResp = (body: unknown) =>
      new Response(JSON.stringify(body), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    vi.stubGlobal('fetch', (url: string) => {
      if (url.includes('/audit')) {
        auditCalls += 1;
        return new Promise<Response>((resolve) => {
          if (auditCalls === 1) resolveLoadRecords = resolve;
          else resolveReloadRecords = resolve;
        });
      }
      if (url.endsWith('/usage')) {
        usageCalls += 1;
        return new Promise<Response>((resolve) => {
          if (usageCalls === 1) resolveUsage1 = resolve;
          else resolveUsage2 = resolve;
        });
      }
      if (url.endsWith('/org/o')) {
        return Promise.resolve(jsonResp({ id: 'o', name: 'Acme', publicLinks: true }));
      }
      if (url.includes('/org/o/members')) {
        return Promise.resolve(jsonResp({ members: [], nextCursor: null }));
      }
      return Promise.resolve(jsonResp([]));
    });

    const admin = new OrgAdmin(organizations(), 'o');
    const firstLoad = admin.load();
    const reload = admin.reloadRecords();
    const newerRecord = { id: 'r-new', action: 'org_audit_exported', createdAt: 200 };
    const staleRecord = { id: 'r-old', action: 'workspace_created', createdAt: 100 };
    resolveReloadRecords(jsonResp([newerRecord]));
    await reload;
    expect(admin.records.map((r) => r.id)).toEqual(['r-new']);
    resolveLoadRecords(jsonResp([staleRecord]));
    await firstLoad;
    expect(admin.records.map((r) => r.id)).toEqual(['r-new']);

    const usagePayload = (canExportAuditLog: boolean) => ({
      enforced: true,
      tier: 'team_pro',
      billingMode: 'flat',
      licensedSeats: null,
      alphaEarlyAdopter: false,
      period: '2026-12',
      resetsAt: 1_800_000_000_000,
      usage: { members: 1, storageBytes: 0, formSubmissions: 0, workspaceMail: 0 },
      entitlements: { canExportAuditLog },
      tiers: [],
    });
    const slowUsage = admin.usage();
    const fastUsage = admin.usage();
    resolveUsage2(jsonResp(usagePayload(true)));
    await fastUsage;
    expect(admin.canExportAuditLog).toBe(true);
    resolveUsage1(jsonResp(usagePayload(false)));
    await slowUsage;
    expect(admin.canExportAuditLog).toBe(true);
  });

  it('sends cursor/search queries on members() and quotes plans on POST /plan-quote', async () => {
    const sent = serve({
      'GET /api/v1/org/o/members': {
        body: {
          members: [{ userId: 'u1', username: 'ada', displayName: 'Ada', role: 'admin' }],
          nextCursor: '1765584000123456_u1',
        },
      },
      'POST /api/v1/org/o/plan-quote': {
        body: {
          billingMode: 'per_seat',
          licensedSeats: 3,
          snappedToFlat: false,
          breakEvenSeats: 5,
          entitlements: { maxMembers: 3 },
        },
      },
    });
    const api = organizations();
    const page = await api.members('o', { cursor: '100_u0', q: 'ada', perPage: 25 });
    expect(page.nextCursor).toBe('1765584000123456_u1');
    expect(page.members.map((m) => m.username)).toEqual(['ada']);

    const quote = await api.quotePlan('o', { tier: 'team', billingMode: 'per_seat', seats: 3 });
    expect(quote.billingMode).toBe('per_seat');
    expect(quote.licensedSeats).toBe(3);

    expect(sent.map(({ method, url, body }) => [method, url, body])).toEqual([
      ['GET', '/api/v1/org/o/members?cursor=100_u0&q=ada&perPage=25', undefined],
      ['POST', '/api/v1/org/o/plan-quote', { tier: 'team', billingMode: 'per_seat', seats: 3 }],
    ]);
  });

  it('transitions to sso and evicts org on 401 sso_required during member search while keeping sign-out reporting', async () => {
    const empty = { body: [] };
    serve({
      'GET /api/v1/org/o': { body: { id: 'o', name: 'Acme', publicLinks: true } },
      'GET /api/v1/org/o/workspaces': empty,
      'GET /api/v1/org/o/members': {
        body: {
          members: [{ userId: 'u1', username: 'ada', displayName: 'Ada', role: 'admin' }],
          nextCursor: 'c1',
        },
      },
      'GET /api/v1/org/o/audit': empty,
    });
    const report = vi.fn();
    const evictOrg = vi.fn();
    const admin = new OrgAdmin(organizations(), 'o', { report, evictOrg });
    await admin.load();
    expect(admin.status).toBe('ready');

    serve({
      'GET /api/v1/org/o/members': {
        status: 401,
        body: { status: 401, reason: 'sso_required', orgId: 'o' },
      },
    });
    await admin.searchMembers('ada');
    expect(admin.status).toBe('sso');
    expect(evictOrg).toHaveBeenCalledExactlyOnceWith('o');
    expect(report).not.toHaveBeenCalled();

    // Real sign-out 401 still reports to shell and sets membersError.
    serve({
      'GET /api/v1/org/o/members': {
        status: 401,
        body: { status: 401, reason: 'unauthorized' },
      },
    });
    const other = new OrgAdmin(organizations(), 'o', { report, evictOrg });
    await other.searchMembers('ada');
    expect(other.membersError).toBe(true);
    expect(report).toHaveBeenCalledExactlyOnceWith('load', expect.any(BackendError));
  });

  it('pages members with cursor and drops stale out-of-order search responses', async () => {
    const [slowAnswer, fastAnswer] = [held<Response>(), held<Response>()];
    serveRoster(({ searchParams }) => {
      if (searchParams.get('q') === 'slow') return slowAnswer.promise;
      if (searchParams.get('q') === 'fast') return fastAnswer.promise;
      return searchParams.get('cursor') === 'c1' ? rosterPage([BEA]) : rosterPage([ADA], 'c1');
    });

    const admin = new OrgAdmin(organizations(), 'o');
    await admin.load();
    expect(admin.members.map((m) => m.userId)).toEqual(['u1']);
    expect(admin.membersNextCursor).toBe('c1');

    await admin.loadMoreMembers();
    expect(admin.members.map((m) => m.userId)).toEqual(['u1', 'u2']);
    expect(admin.membersNextCursor).toBeNull();

    const slow = admin.searchMembers('slow');
    const fast = admin.searchMembers('fast');
    fastAnswer.answer(rosterPage([BEA]));
    await fast;
    expect(admin.members.map((m) => m.userId)).toEqual(['u2']);

    slowAnswer.answer(rosterPage([ADA], 'c-stale'));
    await slow;
    expect(admin.members.map((m) => m.userId)).toEqual(['u2']);
    expect(admin.membersNextCursor).toBeNull();
  });

  it('prevents cursor mixing after a failed search and retries append vs replace correctly', async () => {
    const bob = (id: string, username: string) => ({ ...BEA, userId: id, username });
    let failBobOnce = true;
    let failAppendOnce = true;
    const { asked: urls } = serveRoster(({ searchParams }) => {
      if (searchParams.get('cursor') === 'c-bob') {
        if (!failAppendOnce) return rosterPage([bob('u3', 'bob2')]);
        failAppendOnce = false;
        return answerOf({ status: 500, detail: 'append boom' }, 500);
      }
      if (searchParams.get('q') === 'bob' && !searchParams.has('cursor')) {
        if (!failBobOnce) return rosterPage([bob('u2', 'bob1')], 'c-bob');
        failBobOnce = false;
        return answerOf({ status: 500, detail: 'boom' }, 500);
      }
      return rosterPage([ADA], 'c-unfiltered');
    });

    const admin = new OrgAdmin(organizations(), 'o');
    await admin.load();
    expect(admin.membersNextCursor).toBe('c-unfiltered');

    // Search for "bob" fails on page 1: old cursor is cleared and loadMoreMembers is a no-op.
    await admin.searchMembers('bob');
    expect(admin.membersError).toBe(true);
    expect(admin.membersErrorKind).toBe('replace');
    expect(admin.membersNextCursor).toBeNull();
    const beforeLoadMore = urls.length;
    await admin.loadMoreMembers();
    expect(urls.length).toBe(beforeLoadMore);

    // Retry re-runs page 1 for "bob" (no cursor), never mixing c-unfiltered with q=bob.
    await admin.retryMembers();
    expect(admin.membersError).toBe(false);
    expect(admin.members.map((m) => m.userId)).toEqual(['u2']);
    expect(admin.membersNextCursor).toBe('c-bob');
    expect(urls.some((u) => u.includes('cursor=c-unfiltered') && u.includes('q=bob'))).toBe(false);

    // Append fails -> retryMembers retries the append with cursor=c-bob and appends u3.
    await admin.loadMoreMembers();
    expect(admin.membersError).toBe(true);
    expect(admin.membersErrorKind).toBe('append');
    expect(admin.membersNextCursor).toBe('c-bob');
    await admin.retryMembers();
    expect(admin.membersError).toBe(false);
    expect(admin.members.map((m) => m.userId)).toEqual(['u2', 'u3']);
    expect(admin.membersNextCursor).toBeNull();
  });

  it('preserves loaded depth on role change/removal after load-more and clears membersLoading on failed load', async () => {
    const roster = [ADA, BEA, { ...BEA, userId: 'u3', username: 'cara', displayName: 'Cara' }];
    const memberUrls: string[] = [];
    const { asked } = serveRoster((url) => {
      memberUrls.push(url.href);
      // Bea's role is the new one from the change on.
      const made = asked.some((one) => one.endsWith('/members/u2/role'));
      const now = roster.map((one) => (made && one === BEA ? { ...one, role: 'admin' } : one));
      const perPage = Number(url.searchParams.get('perPage') ?? '1');
      const cursor = url.searchParams.get('cursor');
      const start = cursor ? now.findIndex((m) => m.userId === cursor) + 1 : 0;
      const slice = now.slice(start, start + perPage);
      return rosterPage(slice, start + perPage < now.length ? slice.at(-1)?.userId : null);
    });

    const admin = new OrgAdmin(organizations(), 'o');
    await admin.load();
    expect(admin.members.map((m) => m.userId)).toEqual(['u1']);
    await admin.loadMoreMembers();
    expect(admin.members.map((m) => m.userId)).toEqual(['u1', 'u2']);

    // Mutating a role reloads with perPage=2, keeping both loaded rows intact.
    expect(await admin.setRole('u2', 'admin')).toBe(true);
    expect(memberUrls.at(-1)).toContain('perPage=2');
    expect(admin.members.map((m) => [m.userId, m.role])).toEqual([
      ['u1', 'admin'],
      ['u2', 'admin'],
    ]);

    // A failed full load must clear membersLoading (never stay stuck at true).
    serve({ 'GET /api/v1/org/o': { status: 500, body: { status: 500 } } });
    const failing = new OrgAdmin(organizations(), 'o');
    await failing.load();
    expect(failing.status).toBe('failed');
    expect(failing.membersLoading).toBe(false);
    expect(failing.membersSearching).toBe(false);
  });

  it('does not loop when OrgAdmin.load() runs inside $effect after loadMore and trailing whitespace search', async () => {
    const { asked } = serveRoster(({ searchParams }) =>
      searchParams.get('cursor') === 'c1' ? rosterPage([BEA]) : rosterPage([ADA], 'c1'),
    );
    const orgLoads = (): number => asked.filter((url) => url.endsWith('/org/o')).length;

    const admin = new OrgAdmin(organizations(), 'o');
    const stop = watched(() => {
      void admin.load();
    });
    try {
      await vi.waitFor(() => {
        expect(admin.status).toBe('ready');
      });
      expect(orgLoads()).toBe(1);

      await admin.loadMoreMembers();
      flushSync();
      expect(admin.members.map((m) => m.userId)).toEqual(['u1', 'u2']);

      // Trailing whitespace keeps trimmed query equal to loadedQuery; must not re-fire $effect.
      await admin.searchMembers('   ');
      flushSync();
      await new Promise((resolve) => setTimeout(resolve, 20));
      flushSync();
      expect(orgLoads()).toBe(1);

      await admin.searchMembers('ada');
      await admin.loadMoreMembers();
      await admin.searchMembers('ada  ');
      flushSync();
      await new Promise((resolve) => setTimeout(resolve, 20));
      flushSync();
      expect(orgLoads()).toBe(1);
    } finally {
      stop();
    }
  });

  it('bumps usageRevision immediately on removeMember even when a search supersedes full reload', async () => {
    const reloaded = held<Response>();
    let memberCalls = 0;
    serveRoster(({ searchParams }) => {
      memberCalls += 1;
      if (memberCalls === 1) return rosterPage([ADA, BEA]);
      return searchParams.get('q') === 'ada' ? rosterPage([ADA]) : reloaded.promise;
    });

    const admin = new OrgAdmin(organizations(), 'o');
    await admin.load();
    const beforeRemove = admin.usageRevision;

    const removing = admin.removeMember('u2');
    await vi.waitFor(() => {
      expect(admin.usageRevision).toBe(beforeRemove + 1);
    });
    // Concurrent search supersedes the full-reload roster fetch sequence.
    await admin.searchMembers('ada');
    reloaded.answer(rosterPage([]));
    expect(await removing).toBe(true);
    expect(admin.usageRevision).toBe(beforeRemove + 1);
    expect(admin.members.map((m) => m.userId)).toEqual(['u1']);
  });

  it('preserves > 1,000 loaded member depth across full reload with perPage <= 1000 and cancellation', async () => {
    const total = 1250;
    const allMembers = Array.from({ length: total }, (_, index) => ({
      userId: `u${String(index)}`,
      username: `user${String(index)}`,
      displayName: `User ${String(index)}`,
      role: index === 0 ? 'admin' : 'member',
    }));
    const memberRequests: URL[] = [];
    const secondPage = held<Response>();
    let [holdSecondPage, secondPageAsked] = [false, false];
    serveRoster((url) => {
      memberRequests.push(url);
      if (url.searchParams.get('q') === 'cancel') return rosterPage([allMembers[0]]);
      const perPage = Number(url.searchParams.get('perPage') ?? '600');
      expect(perPage).toBeLessThanOrEqual(1000);
      const cursor = url.searchParams.get('cursor');
      const start = cursor ? Number(cursor.slice(1)) + 1 : 0;
      const slice = allMembers.slice(start, start + perPage);
      if (holdSecondPage && cursor !== null) {
        secondPageAsked = true;
        return secondPage.promise;
      }
      return rosterPage(
        slice,
        start + perPage < total ? `c${String(start + slice.length - 1)}` : null,
      );
    });

    const admin = new OrgAdmin(organizations(), 'o');
    await admin.load(); // 600
    await admin.loadMoreMembers(); // 1200
    expect(admin.members).toHaveLength(1200);
    expect(admin.membersNextCursor).toBe('c1199');

    memberRequests.length = 0;
    await admin.load();
    expect(admin.members).toHaveLength(1200);
    expect(admin.membersNextCursor).toBe('c1199');
    expect(
      memberRequests.map((u) => [u.searchParams.get('cursor'), u.searchParams.get('perPage')]),
    ).toEqual([
      [null, '1000'],
      ['c999', '200'],
    ]);

    // Cancelling mid-pagination via a search prevents stale follow-up pages from overwriting.
    holdSecondPage = true;
    const reloading = admin.load();
    await vi.waitFor(() => {
      expect(secondPageAsked).toBe(true);
    });
    await admin.searchMembers('cancel');
    secondPage.answer(rosterPage(allMembers.slice(1000, 1200), 'c1199'));
    await reloading;
    expect(admin.members.map((m) => m.userId)).toEqual(['u0']);
    expect(admin.membersLoadedQuery).toBe('cancel');
  });
});
