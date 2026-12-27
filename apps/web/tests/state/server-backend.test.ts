/**
 * The backend that calls the server, against a stand-in for `fetch`: what it makes of what it
 * is asked and of the server's shapes. The routes are held by `contract.ts` and `e2e-live/`.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { browserTravelsTo, serverBackend, text } from './support.ts';
import type { ServerBackend } from '$lib/api/backend.ts';
import { cardOfBlock } from '$lib/api/convert.ts';
import { Http, TIME_ZONE_HEADER } from '$lib/api/http.ts';
import { browserTimeZone } from '$lib/regional.ts';
import { isBackendError } from '$lib/state/backend.ts';

interface Sent {
  url: string;
  method: string;
  headers: Record<string, string>;
  body: unknown;
}

/** Answers every request with what `respond` makes of it, and keeps what was sent. */
function serveWith(respond: (request: Sent) => Response | Promise<Response>): Sent[] {
  const sent: Sent[] = [];
  vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
    const body = typeof init?.body === 'string' ? (JSON.parse(init.body) as unknown) : undefined;
    const headers = init?.headers as Record<string, string>;
    const request = { url, method: init?.method ?? 'GET', headers, body };
    sent.push(request);
    return respond(request);
  });
  return sent;
}

/** The server's JSON; an error is its problem details (RFC 9457). */
function answer(body: unknown, status = 200): Response {
  const type = status >= 400 ? 'application/problem+json' : 'application/json';
  const headers = { 'Content-Type': type };
  return new Response(status === 204 ? null : JSON.stringify(body), { status, headers });
}

const problem = (status: number, reason?: string) =>
  answer({ type: '/problems/x', title: 'Refused', status, detail: 'refused', reason }, status);

/** Answers every request with `body`. */
const serve = (body: unknown, status = 200) => serveWith(() => answer(body, status));

/** What was asked, `METHOD path` with the body if there was one. */
const asked = (sent: Sent[]) =>
  sent.map(({ method, url, body }) => {
    const line = `${method} ${url.replace('/api/v1', '')}`;
    return body === undefined ? line : [line, body];
  });

async function refusalOf(request: Promise<unknown>) {
  const refused = await request.catch((error: unknown) => error);
  if (!isBackendError(refused)) throw new Error('not refused');
  return refused;
}

/** A promise that holds whoever waits for it until it is opened. */
function gate(): { opened: Promise<void>; open: () => void } {
  let open!: () => void;
  const opened = new Promise<void>((resolve) => {
    open = resolve;
  });
  return { opened, open };
}

/** In the workspace `w1`. */
let backend: ServerBackend;
beforeEach(() => {
  backend = serverBackend('');
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

type Asking = (backend: ServerBackend) => Promise<unknown>;

const BLOCK = { containerId: 'b', body: null, parentId: 'c', fields: {}, title: '', updatedAt: 2 };
const CARD = { ...BLOCK, id: 'c1', title: 'Card', icon: '', isTemplate: false, properties: {} };
const VIEW = { ...BLOCK, id: 'v', type: 'view', title: 'Board', fields: { hiddenGroups: ['o1'] } };
const BOARD = { id: 'b9', workspaceId: 't', title: 'Plan', properties: {}, cardProperties: [] };

describe('a request', () => {
  it('says the time zone of the device, reading or changing', async () => {
    const sent = serve(undefined, 204);
    backend = serverBackend('/base');
    await backend.signIn('ann@home', 'secret pass');
    await backend.organizations().catch(() => undefined);
    expect(asked(sent)).toEqual([
      ['POST /base/login', { email: 'ann@home', password: 'secret pass' }],
      'GET /base/users/me/organizations',
    ]);
    const zone = browserTimeZone();
    expect(sent.map((one) => one.headers[TIME_ZONE_HEADER])).toEqual([zone, zone]);
  });

  it.each(['', 'auto', 'Mars/Olympus', 'A'.repeat(65), undefined])(
    'is sent without a zone where the browser has none the server takes, or cannot tell: %j',
    async (zone) => {
      const told = vi.spyOn(Intl.DateTimeFormat.prototype, 'resolvedOptions');
      told.mockImplementation(() => {
        throw new RangeError('no zone');
      });
      if (zone !== undefined) browserTravelsTo(zone);
      const sent = serve(undefined, 204);
      await backend.signIn('ann', 'secret pass');
      expect(sent).toHaveLength(1);
      expect(sent[0]?.headers[TIME_ZONE_HEADER]).toBeUndefined();
      expect(sent[0]?.headers['X-Requested-With']).toBe('XMLHttpRequest');
    },
  );

  it('looks a zone up once while it stays the same', async () => {
    serve(undefined, 204);
    await backend.signIn('ann', 'secret pass');
    const created = vi.spyOn(Intl, 'DateTimeFormat');
    await backend.signIn('ann', 'secret pass');
    await backend.signIn('ann', 'secret pass');
    expect(created, 'one read of the zone for each request').toHaveBeenCalledTimes(2);
  });

  it.each<[string, Asking]>([
    ['GET /w/t/users?search=ann+lee', (b) => b.searchUsers('t', 'ann lee')],
    ['GET /w/t/boards/search?q=a+plan', (b) => b.searchBoards('t', 'a plan')],
    ['GET /notifications?page=1&perPage=2', (b) => b.notifications.list({ page: 1, perPage: 2 })],
    ['POST /notifications/read?through=5', (b) => b.notifications.readAll(5)],
    ['POST /notifications/read', (b) => b.notifications.readAll()],
    ['DELETE /users/me/email-change', (b) => b.emailChange.cancel()],
    // No live test takes these three.
    ['DELETE /w/w1/boards/b/views/v', (b) => b.deleteView('b', 'v')],
    ['POST /w/w1/boards/b/views/v/restore', (b) => b.restoreView('b', 'v')],
    [
      'POST /w/w1/boards/b/cards/c/attachments/a/restore',
      (b) => b.restoreAttachment('b', 'c', 'a'),
    ],
  ])('is at its route, its query encoded, without what was not given: %s', async (line, ask) => {
    const sent = serve([]);
    await ask(backend);
    expect(asked(sent)).toEqual([line]);
  });

  it.each<[string, Asking, unknown]>([
    ['container', (b) => b.container('b9'), BOARD],
    ['patchContainer', (b) => b.patchContainer('b9', { title: 'Plan' }), BOARD],
    ['restoreContainer', (b) => b.restoreContainer('b9'), BOARD],
    ['templates', (b) => b.templates('t'), [BOARD]],
    ['duplicateContainer', (b) => b.duplicateContainer('b1', false, 't'), { containers: [BOARD] }],
  ])('is under the own workspace of a board that %s told of', async (_what, learn, told) => {
    const sent = serve(told);
    await learn(backend);
    backend.enter('w3');
    await backend.views('b9').catch(() => undefined);
    await backend.patchCard('b9', 'c9', { title: 'x' }).catch(() => undefined);
    await backend.deleteContainer('b9');
    expect(asked(sent).slice(1)).toEqual([
      'GET /w/t/boards/b9/views',
      ['PATCH /w/t/cards/c9', { title: 'x' }],
      'DELETE /w/t/containers/b9',
    ]);
  });

  it.each<[string, Asking[], unknown[]]>([
    [
      'of a card',
      ['1', '2'].map((title) => (b) => b.patchCard('b', 'c1', { title })),
      ['1', '2'].map((title) => ['PATCH /w/w1/cards/c1', { title }]),
    ],
    [
      'of a view',
      ['1', '2'].map((title) => (b) => b.patchView('b', 'v', { title })),
      ['1', '2'].map((title) => ['PATCH /w/w1/boards/b/views/v', { title }]),
    ],
    [
      'of the sidebar',
      [
        (b) => b.moveContainerToCategory('t', 'b3', 'k', 1),
        (b) => b.patchCategory('t', 'k', { name: 'N' }),
        (b) => b.setContainerHidden('t', 'k', 'b2', true),
        (b) => b.reorderCategories('t', ['k2', 'k']),
      ],
      [
        ['PUT /w/t/categories/k/containers/b3', { index: 1 }],
        ['PATCH /w/t/categories/k', { name: 'N' }],
        ['PUT /w/t/categories/k/containers/b2', { hidden: true }],
        ['PUT /w/t/category-order', ['k2', 'k']],
      ],
    ],
  ])('waits for those made before it, in their order: %s', async (_what, writes, inOrder) => {
    let underWay = 0;
    const sent = serveWith(async () => {
      underWay += 1;
      expect(underWay, 'the one before was answered').toBe(1);
      // The first takes longest: a later one could pass it.
      await new Promise((resolve) => setTimeout(resolve, sent.length === 1 ? 20 : 1));
      underWay -= 1;
      return answer({ ...VIEW, properties: {} });
    });
    await Promise.all(writes.map((write) => write(backend)));
    expect(asked(sent)).toEqual(inOrder);
  });
});

describe('the account on the server', () => {
  it('has its address and the one it waits for; what changes it goes in the body', async () => {
    const own = { id: 'u', username: 'ada', hasPassword: true, email: 'a@old.example' };
    serve(own);
    const { email, hasPassword, pendingEmail } = await backend.me();
    expect([email, hasPassword, pendingEmail]).toEqual(['a@old.example', true, undefined]);
    serve({ ...own, pendingEmail: 'a@new.example' });
    expect(await backend.me()).toMatchObject({ pendingEmail: 'a@new.example' });
    // An address is logged, and kept in histories.
    const sent = serve(undefined, 204);
    await backend.emailChange.request('a@new.example', 'secret pass', 'ko');
    await backend.emailChange.resend('ko');
    await backend.emailChange.confirm('the token');
    const request = { email: 'a@new.example', password: 'secret pass', language: 'ko' };
    expect(asked(sent)).toEqual([
      ['POST /users/me/email-change', request],
      ['POST /users/me/email-change/resend', { language: 'ko' }],
      ['POST /email-change/confirm', { token: 'the token' }],
    ]);
  });

  it('has settings, workspaces, a count of the unread, and links with a token once on', async () => {
    serve({ theme: 'dark', cardOpen: 'center', density: 'compact', haptics: false });
    expect(await backend.settings()).toMatchObject({ theme: 'dark', haptics: false });
    const saved = serve({ theme: 'light', haptics: true });
    await backend.patchSettings({ theme: 'light', haptics: true });
    expect(asked(saved)).toEqual([['PATCH /users/me/settings', { theme: 'light', haptics: true }]]);
    const rest = { orgId: 'o', ssoRequired: false };
    const workspaces = ['guest', 'member', 'admin'].map((role) => ({ ...rest, id: role, role }));
    serve(workspaces.map((one) => ({ ...one, name: `The ${one.id}'s` })));
    const titled = workspaces.map((one) => ({ ...one, title: `The ${one.id}'s` }));
    expect(await backend.workspaces()).toEqual(titled);
    const organizations = [{ id: 'org-1', name: 'Acme', role: 'admin' }];
    serve(organizations);
    expect(await backend.organizations()).toEqual(organizations);
    serve({ count: 3 });
    expect(await backend.notifications.unread()).toBe(3);
    serve({ enabled: false });
    expect(await backend.publicLink('b1')).toEqual({ enabled: false, token: '' });
    const on = { enabled: true, token: 'tok' };
    const sent = serve({ ...on, updatedAt: 3 });
    expect(await backend.setPublicLink('b1', { enabled: true })).toEqual(on);
    await backend.setPublicLink('b1', { enabled: true, regenerate: true });
    // A new token is asked for only when told.
    const [plain, anew] = sent.map((one) => one.body);
    expect([plain, anew]).toEqual([{ enabled: true }, { enabled: true, regenerate: true }]);
  });

  it('asks once for the people by their identifiers, in parts the server takes, not for none', async () => {
    const sent = serve([{ id: 'u1', username: 'ann' }]);
    expect(await backend.usersById('w1', [])).toEqual([]);
    expect(await backend.usersById('w1', ['u1', 'u2', 'u1'])).toMatchObject([{ id: 'u1' }]);
    expect(asked(sent)).toEqual([['POST /w/w1/users', ['u1', 'u2']]]);
    const many = serve([]);
    const ids = Array.from({ length: 450 }, (_, at) => `u${at}`);
    await backend.usersById('w1', [...ids, ...ids]);
    const parts = [ids.slice(0, 200), ids.slice(200, 400), ids.slice(400)];
    expect(many.map((one) => one.body)).toEqual(parts);
  });

  it('makes categories, asking once who it is', async () => {
    const sent = serve({ id: 'me', username: 'me' });
    const made = await backend.createCategory('t', { name: 'Work' });
    await backend.createCategory('t', { name: 'Next' });
    expect(asked(sent)).toEqual([
      'GET /users/me',
      ['POST /w/t/categories', { name: 'Work', userId: 'me', workspaceId: 't' }],
      ['POST /w/t/categories', { name: 'Next', userId: 'me', workspaceId: 't' }],
    ]);
    expect(made).toMatchObject({ containerIds: [], hiddenContainerIds: [] });
  });
});

describe('the problems of the server', () => {
  it('are read as the problem details the server sends', async () => {
    const reason = 'invalid_credentials';
    const type = '/problems/invalid-credentials';
    const told = { type, status: 403, reason, limit: 7, retryAfter: 3, requestId: 'r1' };
    const rest = { title: 'Refused', detail: 'wrong password', instance: 'urn:uuid:r1' };
    const old = { pointer: '/oldPassword', reason };
    const page = { parameter: 'page', reason: 'invalid' };
    const errors = [old, { ...page, detail: 'prose' }, { pointer: '/x' }, 'nothing'];
    serve({ ...told, ...rest, errors }, 403);
    const refused = await refusalOf(backend.changePassword('wrong', 'new secret'));
    expect(refused).toMatchObject({ ...told, message: 'wrong password' });
    // An entry that does not say why is no entry; prose detail is never carried on errors[].
    expect(refused.errors).toEqual([old, page]);
    expect(refused.refusalAt('/oldPassword')?.reason).toBe(reason);
    expect(refused.refusalAt('/email')).toBeUndefined();
  });

  it("go by the status alone when an error answer is not the server's", async () => {
    // A proxy's page, or the old shape: nothing of it is read.
    const old = { error: 'conflict', message: 'x', reason: 'r', field: 'f' };
    const headers = { 'Content-Type': 'application/json' };
    serveWith(() => new Response(JSON.stringify(old), { status: 502, headers }));
    const plain = { status: 500, type: 'about:blank', reason: undefined, errors: [] };
    expect(await refusalOf(backend.me())).toMatchObject(plain);
  });

  const [body, readAt] = [text('x'), 1];
  it.each<[string, Asking, number, number]>([
    ['a comment', (b) => b.patchComment('b', 'm', { body, readAt }, 'c'), 404, 1],
    ['a view', (b) => b.patchView('b', 'v', { updatedFields: { hiddenGroups: [] } }), 404, 1],
    ['a category', (b) => b.patchCategory('t', 'k9', { name: 'X' }), 404, 1],
    // These are foreseen, and nothing is sent.
    ['a comment of no text', (b) => b.patchComment('b', 'm', { body: null, readAt }, 'c'), 400, 0],
    ['a role out of the contract', (b) => b.patchContainer('b', { minimumRole: 'admin' }), 400, 0],
  ])('are passed on without asking again: %s', async (_what, ask, status, requests) => {
    const sent = serve({ type: '/problems/not-found', status: 404 }, 404);
    expect((await refusalOf(ask(backend))).status).toBe(status);
    expect(sent).toHaveLength(requests);
  });
});

describe('a card on the server', () => {
  it('has comments sent with the time they were read, which the answer says anew', async () => {
    const body = text('New');
    const sent = serve({ ...BLOCK, id: 'm', updatedAt: 9, body });
    const changed = await backend.patchComment('b', 'm', { body, readAt: 7 }, 'c');
    expect(asked(sent)).toEqual([['PATCH /w/w1/boards/b/cards/c/comments/m', { body, readAt: 7 }]]);
    expect(changed).toMatchObject({ id: 'm', type: 'comment', body, updatedAt: 9 });
  });

  it('has comments with their editor and their earlier texts', async () => {
    const edited = { ...BLOCK, id: 'n', body: text('Body'), editedAt: 9, modifiedBy: 'u2' };
    // One stored before comments had bodies: its title, a paragraph a line.
    const sent = serve([edited, { ...BLOCK, id: 'm', title: 'Looks good\nShip it' }]);
    const paragraphs = ['Looks good', 'Ship it'].flatMap((line) => text(line).content ?? []);
    expect(await backend.comments('b', 'c')).toMatchObject([
      edited,
      { id: 'm', body: { type: 'doc', content: paragraphs } },
    ]);
    expect(asked(sent)).toEqual(['GET /w/w1/boards/b/cards/c/comments']);
    const versions = [
      { version: 1, body: text('Before'), writtenBy: 'u1', writtenAt: 5 },
      { version: 3, body: null, writtenBy: 'u2', writtenAt: 8 },
    ];
    serve(versions);
    expect(await backend.commentVersions('b', 'm', 'c')).toEqual(versions);
  });

  it('has attachments by their files, and one without `fileId` as of no file', async () => {
    const fields = { fileId: 'f1', size: 120, contentType: 'application/pdf' };
    const block = { ...BLOCK, id: 'a', title: 'plan.pdf', fields };
    serve([block, { ...block, fields: { attachmentId: 'f0' } }]);
    expect(await backend.attachments('b', 'c')).toMatchObject([
      { id: 'a', name: 'plan.pdf', ...fields },
      { id: 'a', name: 'plan.pdf', fileId: '', size: 0, contentType: '' },
    ]);
  });

  it('is made from a draft, its body along; a copy tells nobody whom it names', async () => {
    const properties = { status: 'todo' };
    const sent = serve({ ...CARD, properties });
    const card = await backend.createCard('b', { properties });
    expect(card).toMatchObject({ id: 'c1', type: 'card', fields: { properties } });
    await backend.createCard('b', { title: 'Copy', body: text('x'), quiet: true });
    const made = { title: '', icon: '', isTemplate: false, properties };
    expect(asked(sent)).toMatchObject([
      ['POST /w/w1/boards/b/cards', made],
      ['POST /w/w1/boards/b/cards?disableNotify=true', { title: 'Copy', body: text('x') }],
    ]);
  });

  it.each([
    [{ title: 'New' }, false],
    [{ updatedProperties: { b: '4' }, deletedProperties: ['a'] }, false],
    [{ title: 'T', deletedProperties: ['a'] }, false],
    // As undo and redo do, telling nobody whom it gives the card to.
    [{ updatedProperties: { a: '2' } }, true],
  ])('is changed by %j alone, without being read; quietly: %s', async (patch, quiet) => {
    const sent = serve({ ...CARD, properties: { b: '4', c: '3' } });
    const changed = await backend.patchCard('b', 'c1', patch, { quiet });
    const line = `PATCH /w/w1/cards/c1${quiet ? '?disableNotify=true' : ''}`;
    expect(asked(sent)).toEqual([[line, patch]]);
    expect(changed.fields.properties).toEqual({ b: '4', c: '3' });
  });

  it('has its badges from the server, and those of a change message from its summary', async () => {
    const badges = { hasBody: true, tasksTotal: 3, tasksDone: 1 };
    serve({ ...CARD, ...badges, lastCommentAt: 44 });
    const changed = await backend.patchCard('b', 'c1', { title: 'x' });
    expect(changed).toMatchObject({ ...badges, lastCommentAt: 44 });
    expect(changed).not.toHaveProperty('body');
    // The block of a change message has no body; its summary says how its tasks stand.
    const who = { createdAt: 1, createdBy: 'u', modifiedBy: 'u' };
    const summary = { ...badges, preview: { imageFileId: '', text: '' } };
    const block = cardOfBlock({ ...BLOCK, ...who, id: 'c2', type: 'card' }, summary);
    expect(block).toMatchObject(badges);
    expect(block).not.toHaveProperty('body');
    // A change message does not say when the last comment was posted.
    expect(block.lastCommentAt).toBeUndefined();
  });
});

describe('boards and views on the server', () => {
  it('adds a member with the role asked for, and has them as the answer says', async () => {
    const member = { containerId: 'b1', userId: 'u2', role: 'commenter' };
    const sent = serve(member);
    expect(await backend.addMember('b1', 'u2', 'commenter')).toMatchObject(member);
    const request = { userId: 'u2', role: 'commenter' };
    expect(asked(sent)).toEqual([['POST /w/w1/containers/b1/members', request]]);
  });

  it('sends a view only what its patch has, in one request, and takes it as answered', async () => {
    const sent = serve(VIEW);
    const updatedFields = { hiddenGroups: ['o1', 'o2'] };
    const patch = { title: 'Renamed', updatedFields, deletedFields: ['sort'], readAt: 3 };
    const view = await backend.patchView('b', 'v', { ...patch, parentId: 'p', type: 'view' });
    expect(asked(sent)).toEqual([['PATCH /w/w1/boards/b/views/v', patch]]);
    expect(view).toMatchObject({ title: 'Board', fields: { hiddenGroups: ['o1'] } });
  });

  it.each([{}, { after: null }])('makes a view, its type beside its fields: %j', async (place) => {
    const fields = { viewType: 'calendar', dateProperty: 'due' };
    const sent = serve({ view: { ...VIEW, fields }, companionViews: [] }, 201);
    const draft = { title: 'Due', fields: fields as never, ...place };
    const view = await backend.createView('b', draft);
    const request = { title: 'Due', viewType: 'calendar', fields, ...place };
    expect(asked(sent)).toEqual([['POST /w/w1/boards/b/views', request]]);
    expect(view).toMatchObject({ id: 'v', fields: { viewType: 'calendar' } });
  });

  /**
   * A server of one view that refuses a stale `readAt` (409); the patches it was sent. Another
   * editor gives the view the order `moved` after it is read and before it is written.
   */
  function oneView(updatedAt: number, order?: string, moved?: string): unknown[] {
    const patches: unknown[] = [];
    serveWith(({ method, body }) => {
      if (method === 'PATCH') {
        const patch = body as { readAt?: number; updatedFields?: { order?: string } };
        patches.push(patch);
        if (moved) [order, moved, updatedAt] = [moved, undefined, updatedAt + 2];
        if (patch.readAt !== undefined && patch.readAt !== updatedAt) return problem(409);
        updatedAt += 1;
        order = patch.updatedFields?.order ?? order;
      }
      return answer({ ...VIEW, updatedAt, fields: { ...VIEW.fields, order } });
    });
    return patches;
  }

  it('sends the time a view was read, forwarded along queued writes until one fails', async () => {
    const placed = (order: string, readAt: number) => ({ updatedFields: { order }, readAt });
    const place = (order: string, at: number) => backend.patchView('b', 'v', placed(order, at));
    const statuses = async (writes: Promise<unknown>[]) =>
      (await Promise.allSettled(writes)).map((write) => write.status);

    // Two queued conditional writes with the same initial readAt: the second advances to 11.
    let patches = oneView(10);
    const [first, second] = await Promise.all([place('V', 10), place('W', 10)]);
    expect([first.updatedAt, second.updatedAt]).toEqual([11, 12]);
    // One after them, from the answer, goes through without word of it over the socket.
    expect((await place('U', second.updatedAt)).updatedAt).toBe(13);
    expect(patches).toEqual([placed('V', 10), placed('W', 11), placed('U', 12)]);
    // When the first fails with 409, the second keeps its stale readAt and also gets 409.
    patches = oneView(20);
    expect(await statuses([place('X', 13), place('Y', 13)])).toEqual(['rejected', 'rejected']);
    expect(patches).toEqual([placed('X', 13), placed('Y', 13)]);
    // An unconditional write over a view somebody else already bumped does not advance a
    // stale queued readAt; nor over one somebody moved between its read and its write.
    for (const moved of [undefined, 'Z']) {
      const stale = moved ? 10 : 20;
      patches = oneView(moved ? 10 : 30, 'V', moved);
      const rename = backend.patchView('b', 'v', { title: 'Renamed' });
      expect(await statuses([rename, place('X', stale)])).toEqual(['fulfilled', 'rejected']);
      expect(patches).toEqual([{ title: 'Renamed' }, placed('X', stale)]);
    }
  });

  const cardProperties = [{ id: 's', name: 'Status', type: 'select' as const, options: [] }];
  const firstView = { title: 'Table', viewType: 'table', fields: { viewType: 'table' } };
  it.each([
    ['its first view', { cardProperties }, { cardProperties, firstView }],
    ['the view of a scaffold', { scaffold: true }, { scaffold: true }],
  ])('makes a board in one request with %s, which is read', async (_what, draft, request) => {
    const sent = serveWith(({ method }) => answer(method === 'POST' ? BOARD : [VIEW]));
    const view = { title: 'Table', fields: { viewType: 'table' } as never };
    const made = await backend.createBoard('t', { title: 'Plan', ...draft }, view);
    const plain = { visibility: 'private', title: 'Plan', description: '', icon: '' };
    expect(asked(sent)).toEqual([
      ['POST /w/t/boards', { ...plain, ...request }],
      'GET /w/t/boards/b9/views',
    ]);
    expect(made).toMatchObject({ board: { id: 'b9' }, view: { id: 'v', title: 'Board' } });
  });

  it('reads templates, copies a board either way, and is told the welcome board by its id', async () => {
    serve([{ ...BOARD, isTemplate: true, isBuiltin: true }]);
    expect(await backend.templates('t')).toMatchObject([{ isTemplate: true, isBuiltin: true }]);
    const sent = serve({ containers: [BOARD], blocks: [] }, 201);
    expect((await backend.duplicateContainer('b1', false, 't')).id).toBe('b9');
    await backend.duplicateContainer('b1', true, 't');
    expect(asked(sent)).toEqual([
      'POST /w/w1/containers/b1/duplicate?asTemplate=false&toWorkspace=t',
      'POST /w/w1/containers/b1/duplicate?asTemplate=true&toWorkspace=t',
    ]);
    serve({ boardId: 'w1' });
    expect(await backend.onboard('t')).toBe('w1');
  });
});

describe('the session while its password changes', () => {
  const ROUTE = '/api/v1/users/me/password';

  /**
   * A server whose session has a new cookie after each of `changes` of the password, once that
   * lets it through, and that takes only the last one: what came with one before is refused
   * with 401, once `slow` lets that through. What was asked, and with the how manyeth cookie.
   */
  function rotating(
    changes: Promise<void>[],
    { slow, onCall }: { slow?: Promise<void>; onCall?: (nth: number) => void } = {},
  ): string[] {
    let cookie = 0;
    const calls: string[] = [];
    serveWith(async ({ method, url }) => {
      const used = cookie;
      calls.push(`${method} ${url.replace('/api/v1', '')} [${used}]`);
      onCall?.(calls.length);
      if (url.startsWith(ROUTE)) {
        await changes[used];
        cookie += 1;
        return answer(null, 204);
      }
      if (used < changes.length) {
        await slow;
        return problem(401);
      }
      return url.includes('/files/') ? new Response('ok') : answer(method === 'GET' ? [] : [CARD]);
    });
    return calls;
  }

  it('keeps its connection, and asks on it again for its workspace once entered again', async () => {
    const connect = vi.fn(
      class extends EventTarget {
        send = vi.fn<(data: string) => void>();
        close = vi.fn();
      },
    );
    vi.stubGlobal('WebSocket', connect);
    serve(undefined, 204);
    const unwatch = backend.watchSelf(() => undefined);
    await vi.waitFor(() => {
      expect(connect).toHaveBeenCalledOnce();
    });
    const socket = connect.mock.instances[0];
    const heard = () => socket?.send.mock.calls.map(([data]) => JSON.parse(data) as unknown);
    const subscribe = { type: 'subscribeWorkspace', workspaceId: 'w1' };
    socket?.dispatchEvent(new Event('open'));
    // The account was given its first password: the server ends what the session follows
    // of its own space, and ignores the asking again that the page answers with.
    const data = JSON.stringify({ type: 'workspaceUnsubscribed', workspaceId: 'w1' });
    socket?.dispatchEvent(new MessageEvent('message', { data }));
    expect(heard()).toEqual([subscribe, subscribe]);
    await backend.confirmPassword('a long password');
    await new Promise((done) => setTimeout(done, 20));
    // No new connection: the server takes this one as the session's that it is now.
    expect(connect).toHaveBeenCalledOnce();
    expect(socket?.close).not.toHaveBeenCalled();
    // The workspace entered again (`Workspace.enter`): what was ignored is asked for again.
    backend.enter('w1');
    expect(heard()).toEqual([subscribe, subscribe, subscribe]);
    unwatch();
  });

  it('sends a GET and a POST again that were refused while setPassword rotates the cookie', async () => {
    const { opened, open } = gate();
    const calls = rotating([opened]);
    const setting = backend.setPassword('a long password');
    const both = Promise.all([backend.boards('w1'), backend.usersById('w1', ['c1'])]);
    await Promise.resolve();
    open();
    await setting;
    expect(await both).toMatchObject([[], [{ id: 'c1' }]]);
    const [read, post] = ['GET /w/w1/boards', 'POST /w/w1/users'];
    const change = 'PUT /users/me/password [0]';
    expect(calls).toEqual([change, `${read} [0]`, `${post} [0]`, `${read} [1]`, `${post} [1]`]);
  });

  it('sends a slow request again, bytes too, whose 401 arrives after confirmPassword', async () => {
    const { opened, open } = gate();
    rotating([Promise.resolve()], { slow: opened });
    const boards = backend.boards('w1');
    const bytes = backend.fileBytes('b1', 'f1');
    await backend.confirmPassword('a long password');
    open();
    expect(await boards).toEqual([]);
    expect(await (await bytes).text()).toBe('ok');
  });

  const set: Asking = (b) => b.setPassword('a long password');
  it.each<[string, Asking, number, string | undefined, number]>([
    ['a session lost with no change', () => Promise.resolve(), 204, undefined, 1],
    ['one beside a refused change', (b) => b.changePassword('no', 'new one'), 403, undefined, 1],
    // Signed out from elsewhere right after: sent again once, under the new cookie.
    ['one revoked after the change', set, 204, undefined, 2],
    ['an account that is leaving', set, 204, 'account_deletion_pending', 1],
  ])('does not hide %s', async (_what, change, status, reason, tries) => {
    const { opened, open } = gate();
    const sent = serveWith(async ({ url }) => {
      if (url !== ROUTE) return problem(401, reason);
      await opened;
      return status === 204 ? answer(null, 204) : problem(status, 'invalid_credentials');
    });
    const both = Promise.allSettled([change(backend), backend.boards('w1')]);
    await Promise.resolve();
    open();
    expect(await both).toMatchObject([
      status === 204 ? { status: 'fulfilled' } : { status: 'rejected', reason: { status } },
      { status: 'rejected', reason: { status: 401, reason } },
    ]);
    expect(sent.filter((one) => one.url !== ROUTE)).toHaveLength(tries);
  });

  it('lets a request go that is given up while it waits, with no stale 401', async () => {
    const { opened, open } = gate();
    rotating([opened]);
    const http = new Http('');
    const change = { method: 'PUT', json: { password: 'a long password' }, rotates: true } as const;
    const setting = http.request(ROUTE, {}, change);
    const abort = new AbortController();
    const file = { workspaceId: 'w1', containerId: 'b1', fileId: 'f1' };
    const path = '/api/v1/w/{workspaceId}/containers/{containerId}/files/{fileId}';
    const bytes = http.bytes(path, file, {}, abort.signal);
    const boards = http.request('/api/v1/w/{workspaceId}/boards', file, abort);
    await Promise.resolve();
    await Promise.resolve();
    abort.abort();
    // bytes() reports status-0 no answer (never stale 401); request() rethrows the AbortError.
    await expect(bytes).rejects.toMatchObject({ status: 0 });
    await expect(boards).rejects.toThrow();
    open();
    await setting;
  });

  it('survives setPassword and confirmPassword back to back, up to the cap of tries', async () => {
    const [setting, confirming] = [gate(), gate()];
    let confirmed: Promise<void> | undefined;
    const calls = rotating([setting.opened, confirming.opened], {
      // The read sent again under the first new cookie starts the second change.
      onCall: (nth) => {
        if (nth === 3) confirmed = backend.confirmPassword('a long password');
      },
    });
    const changed = backend.setPassword('a long password');
    const boards = backend.boards('w1');
    await Promise.resolve();
    setting.open();
    await changed;
    // Let that read be refused before the second change is through.
    await Promise.resolve();
    await Promise.resolve();
    confirming.open();
    await confirmed;
    expect(await boards).toEqual([]);
    expect(calls.filter((call) => call.startsWith('GET'))).toHaveLength(3);
  });
});
