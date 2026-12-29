/**
 * Blue-team regression tests of what is torn down as access is lost: the lock, the
 * entry and the pruning of a workspace, probe by probe. The overlays, the accounts
 * and the sign-in addresses are in `blue-team-isolation.test.ts`.
 */
import { cleanup } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { forgetUnscoped } from '../../../src/app/last-workspace.ts';
import { viewerChunk } from '$lib/components/file-viewer/chunk.svelte.ts';
import { viewing } from '$lib/components/file-viewer/viewing.svelte.ts';
import { BackendError } from '$lib/state/backend.ts';
import { embeddedBoards } from '$lib/state/embedded-board.svelte.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
import { TodayHubStore } from '$lib/state/today-hub.svelte.ts';
import { UploadKept } from '$lib/state/transfers.svelte.ts';

import { settle } from '../../state/support.ts';
import { holdNext } from '../../support/held.ts';
import {
  seeded,
  startUpload,
  holdEmbedded,
  boardAndCard,
  passwordAsked,
  ssoAsked,
  relist,
  areForgotten,
  uuid,
  linked,
  openFile,
  routerAt,
  renderShellHost,
  hubWithDiary,
} from './blue-team.support.ts';

beforeEach(() => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe = vi.fn();
      unobserve = vi.fn();
      disconnect = vi.fn();
    },
  );
  localStorage.clear();
  sessionStorage.clear();
  history.replaceState(null, '', '/');
  viewing.forget();
  forgetUnscoped();
});

afterEach(() => {
  cleanup();
  viewing.forget();
  forgetUnscoped();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('PR #162 R2 probes P1-P9 and N4 lock/entry/prune mutation coverage', () => {
  it('P1 & n3: preserves template board and course titles across resync/pruneContainers and deduplicates prune evictions', async () => {
    const { workspace, backend, world, board, info } = await seeded();
    const templateBoard = await workspace.createTemplateFromBoard(board.boardId);
    if (!templateBoard) throw new Error('failed to create template board');
    const [templateCard] = await backend.cards(templateBoard.id);
    const sourceCourse = await backend.course.createCourse(info.id, {
      title: 'Source Course',
      visibility: 'private',
    });
    await backend.course.createUnit(sourceCourse.id, { kind: 'unit', title: 'Template Lesson' });
    const templateCourse = await workspace.createTemplateFromBoard(sourceCourse.id);
    if (!templateCourse) throw new Error('failed to create template course');
    const [templateUnit] = await backend.course.units(templateCourse.id);
    if (!templateCard || !templateUnit) throw new Error('missing template card or unit');

    const titles = referenceTitles(workspace);
    expect(await titles.seen(templateCard.id)).toBe(true);
    expect(await titles.seen(templateUnit.id)).toBe(true);
    const areKnown = (): void => {
      expect(titles.of(templateCard.id)?.title).toBe(templateCard.title);
      expect(titles.of(templateUnit.id)?.title).toBe('Template Lesson');
    };
    areKnown();
    await settle();

    // `resync` refreshes the sidebar (`containers` excludes templates) and calls `pruneContainers`.
    world.tellUsers([backend.userId], { kind: 'resync' });
    for (let i = 0; i < 6; i += 1) {
      await settle();
      areKnown();
    }

    // n3: Multiple cached entries on one removed container trigger `evictContainer` once, not per entry.
    for (const c of board.realCards.slice(0, 2)) expect(await titles.seen(c.id)).toBe(true);
    const evictContainerSpy = vi.spyOn(titles, 'evictContainer');
    titles.pruneContainers(info.id, new Set());
    expect(evictContainerSpy).toHaveBeenCalledTimes(workspace.containers.length);
  });

  it.each([403, 404] as const)(
    'P2: %i in refreshWorkspaceSidebar tears down uploads, embedded boards, and titles after switching workspaces (N2)',
    async (status) => {
      const { workspace, backend, world, board, info, card, other } = await seeded();
      const uploadA = startUpload(workspace, `refused-${status}.pdf`);
      const embeddedA = await holdEmbedded(workspace, board.boardId);
      expect(await referenceTitles(workspace).seen(card.id)).toBe(true);
      const boardsA = holdNext(vi.spyOn(workspace.backend, 'boards'));
      world.tellUsers([backend.userId], { kind: 'resync' });
      await Promise.resolve();

      // Switch to another workspace before the first one's sidebar refresh fails.
      await workspace.enter(other.id);
      const uploadB = startUpload(workspace, 'active-ws-b.pdf');
      boardsA.refuse(new BackendError(status));
      await settle();

      expect(uploadA.aborted()).toBe(true);
      await uploadA.fail(new UploadKept(new Error('attached before 403')));
      expect(workspace.transfers.list.map((t) => t.name)).toEqual(['active-ws-b.pdf']);
      expect(embeddedA.isClosed()).toBe(true);
      expect(uploadB.aborted()).toBe(false);
      expect(workspace.entered).toBe('ready');
      // The first workspace's title was actually purged from `#known` (`${wsA.id}/${cardA.id}`).
      await areForgotten(workspace, [card.id], info);
      await uploadB.fail();
    },
  );

  it('P3, P4, P5 & m31/m34/m36: blocks stale in-flight ReferenceTitles responses across pruneContainers, pruneWorkspaces, evictContainer, evictWorkspace, and fresh close()', async () => {
    const { workspace, board, info, other } = await seeded();
    const droppedBoard = await workspace.createBoard({ title: 'Dropped Board' });
    if (!droppedBoard) throw new Error('failed to create dropped board');
    const titles = referenceTitles(workspace);
    const { references } = workspace.backend;
    const holdsNext = (name: 'resolve' | 'to' | 'search') => holdNext(vi.spyOn(references, name));
    /** Longer than `search()` waits before it asks. */
    const debounced = () => new Promise((resolve) => setTimeout(resolve, 170));

    // P3: In-flight `of`, `to`, and `search` for a dropped container that has no `#known` entries yet.
    const stale = ['c301', 'c302', 'c303'].map((tail) =>
      linked(tail, 'Stale Pruned Container', droppedBoard.id),
    );
    const [staleOf, staleTo, staleSearch] = stale;
    if (!staleOf || !staleTo || !staleSearch) throw new Error('three blocks');
    const [resolveP3, toP3, searchP3] = [
      holdsNext('resolve'),
      holdsNext('to'),
      holdsNext('search'),
    ];
    expect(titles.of(staleOf.id)).toBeUndefined();
    const askedP3 = [titles.to(uuid('beef')), titles.search('pruned')];
    await debounced();
    titles.pruneContainers(info.id, new Set([board.boardId]));
    resolveP3.answer([staleOf]);
    toP3.answer([staleTo]);
    searchP3.answer([staleSearch]);
    await Promise.all(askedP3);
    await settle();
    for (const { id } of stale) expect(titles.of(id)).toBeNull();

    // m36: Direct `evictContainer` blocks in-flight `to()` on that container.
    const evicted = linked('c304', 'Stale Evicted Container', board.boardId);
    const toM36 = holdsNext('to');
    const pendingM36 = titles.to(uuid('bee2'));
    titles.evictContainer(board.boardId);
    toM36.answer([evicted]);
    await pendingM36;
    expect(titles.of(evicted.id)).toBeNull();

    // P5 & m31: Debounced `search()` across `evictWorkspace` asks after eviction and holds fresh answer (P5),
    // while an already in-flight `to()` started before `evictWorkspace` is discarded by `#set` (m31).
    const toM31 = holdsNext('to');
    const freshP5 = linked('c306', 'Fresh Post-Evict', board.boardId);
    vi.spyOn(references, 'search').mockResolvedValueOnce([freshP5]);
    const inFlightM31 = titles.to(uuid('bee3'));
    const debouncedP5 = titles.search('fresh');
    titles.evictWorkspace(info.id);
    const staleM31 = linked('c305', 'Stale Before Evict', board.boardId);
    toM31.answer([staleM31]);
    await inFlightM31;
    await debouncedP5;
    expect(titles.of(freshP5.id)?.title).toBe('Fresh Post-Evict');
    await areForgotten(workspace, [staleM31.id]);

    // P4: `to()` and `search()` in flight for a workspace with NO keys in `#known`, left and pruned.
    titles.evictWorkspace(info.id);
    const [toP4, searchP4] = [holdsNext('to'), holdsNext('search')];
    const askedP4 = [titles.to(uuid('bee4')), titles.search('locked')];
    await debounced();
    await workspace.enter(other.id);
    await areForgotten(workspace, [uuid('b0b0')]);
    relist(workspace, info.id, { passwordRequired: true });
    workspace.pruneWorkspaces();
    const staleP4 = ['c401', 'c402'].map((tail) =>
      linked(tail, 'Stale Locked Workspace A', board.boardId),
    );
    toP4.answer(staleP4.slice(0, 1));
    searchP4.answer(staleP4.slice(1));
    await Promise.all(askedP4);
    await areForgotten(
      workspace,
      staleP4.map((one) => one.id),
      info,
    );
  });

  it('m34: close() on a brand-new Workspace (where workspaceEpoch was never bumped) invalidates in-flight to() and of()', async () => {
    const { workspace, board } = await seeded();
    const titles = referenceTitles(workspace);
    const to = holdNext(vi.spyOn(workspace.backend.references, 'to'));
    const stale = linked('c409', 'Stale Across Fresh Close', board.boardId);
    const pendingClose = titles.to(uuid('bee9'));
    titles.close();
    to.answer([stale]);
    await pendingClose;
    await areForgotten(workspace, [stale.id]);
  });

  it('P6 (n1): purges dismissed uploads still in #running on pruneWorkspaces so UploadKept cannot resurrect them', async () => {
    const { workspace, info } = await seeded();
    const upload = startUpload(workspace, 'dismissed-personal.pdf');
    // Dismissing removes from `transfers.list`, leaving the aborted upload in `#running` until `send` settles.
    workspace.transfers.dismiss(upload.id);
    expect(workspace.transfers.list).toEqual([]);
    relist(workspace, info.id, { passwordRequired: true });
    workspace.pruneWorkspaces();
    await upload.fail(new UploadKept(new Error('already attached')));
    expect(workspace.transfers.list).toEqual([]);
    expect(workspace.transfers.said).toEqual([]);
  });

  it('P7, P8, P9 & m41 (n2a/b/c): TodayHubStore ignores late 401 after close, keeps cache on 404/429, refuses on 403, and hides diaries immediately on external lock', async () => {
    const { workspace, diary, hub, titles, ownListed } = await hubWithDiary('Secret Journal');

    // P7: Late 401 after `hub.close()` must NOT call `workspace.ends()` or sign out.
    const closedHub = new TodayHubStore(workspace);
    const read = vi.spyOn(diary, 'diaries');
    const lateDiaries = holdNext(read);
    const pendingLoad = closedHub.load();
    closedHub.close();
    lateDiaries.refuse(new BackendError(401, { reason: 'unauthenticated' }));
    await pendingLoad;
    expect(workspace.status).toBe('ready');
    expect(ownListed()?.passwordRequired).not.toBe(true);

    // P8: 404 (deleted volume's runs) and 429 preserve cached diaries; 403 clears them.
    await hub.load();
    expect(titles()).toEqual(['Secret Journal']);
    vi.spyOn(diary, 'runs').mockRejectedValueOnce(new BackendError(404));
    await hub.load();
    expect(titles()).toEqual(['Secret Journal']);
    read.mockRejectedValueOnce(new BackendError(429));
    await hub.load();
    expect(titles()).toEqual(['Secret Journal']);
    read.mockRejectedValueOnce(new BackendError(403));
    await hub.load();
    expect(hub.diaries).toEqual([]);

    // Re-load, then P9: another request discovers Personal Space password lock -> `hub.diaries` is `[]` immediately without `hub.load()`.
    await hub.load();
    expect(titles()).toEqual(['Secret Journal']);
    workspace.ends(passwordAsked());
    expect(hub.diaries).toEqual([]);

    // m41: Loading while Personal Space is locked keeps diaries empty and resets `#diariesRead`.
    await hub.load();
    expect(hub.diaries).toEqual([]);
    hub.close();
  });

  it('N4: pins dropPersonal from shared screen, dropOrg from another workspace, routine evictOrg, evictContainer, live load() clear, and missing/sso/password entry & revalidation', async () => {
    const { workspace, own, shared } = await seeded();
    const embed = (boardId: string) => embeddedBoards(workspace).hold(boardId).store;
    const titles = referenceTitles(workspace);

    // 1. Seed Personal Space (`own`) with a board, upload, held embedded board, and reference title,
    //    then switch to `shared` and trigger a personal password lock (ONLY `dropPersonal` acts!).
    await workspace.enter(own.id);
    const { board: ownBoard, card: ownCard } = await boardAndCard(workspace);
    expect(await titles.seen(ownCard.id)).toBe(true);
    const heldOwn = embed(ownBoard.boardId);
    const ownUpload = startUpload(workspace, 'own-secret.pdf');
    await workspace.enter(shared.id);
    expect(workspace.info?.id).toBe(shared.id);
    workspace.ends(passwordAsked());
    expect(ownUpload.aborted()).toBe(true);
    expect(heldOwn.isClosed()).toBe(true);
    await areForgotten(workspace, [ownCard.id], own);
    await ownUpload.fail();

    // 2. Tag `shared` with `orgId: 'org-alpha'`; verify routine `evictOrg` preserves live state (m21b),
    //    then switch away and trigger `sso_required` for `'org-alpha'` (ONLY `dropOrg` acts!).
    relist(workspace, shared.id, { orgId: 'org-alpha' });
    relist(workspace, own.id, { passwordRequired: false });
    if (workspace.info?.id === shared.id) {
      workspace.info = { ...workspace.info, orgId: 'org-alpha' };
    }
    const { board: sharedBoard, card: sharedCard } = await boardAndCard(workspace);
    expect(await titles.seen(sharedCard.id)).toBe(true);
    const heldOrg = embed(sharedBoard.boardId);
    const orgUpload = startUpload(workspace, 'org-doc.pdf');
    workspace.evictOrg('org-alpha');
    expect(orgUpload.aborted()).toBe(false);
    expect(heldOrg.isClosed()).toBe(false);
    expect(titles.of(sharedCard.id)?.title).toBe(sharedCard.title);

    // m11: `workspace.evictContainer` closes held embedded board and marks title `null`.
    const extraBoard = await workspace.createBoard({ title: 'Temp Container' });
    if (!extraBoard) throw new Error('missing extra board');
    const extraCard = await workspace.backend.createCard(extraBoard.id, { title: 'Temp Card' });
    expect(await titles.seen(extraCard.id)).toBe(true);
    const heldExtra = embed(extraBoard.id);
    workspace.evictContainer(extraBoard.id);
    expect(heldExtra.isClosed()).toBe(true);
    expect(titles.of(extraCard.id)).toBeNull();

    // Switch to `own` and trigger SSO lock for `'org-alpha'` (`dropOrg`).
    await workspace.enter(own.id);
    workspace.ends(ssoAsked('org-alpha'));
    expect(orgUpload.aborted()).toBe(true);
    expect(heldOrg.isClosed()).toBe(true);
    await areForgotten(workspace, [sharedCard.id], { ...shared, orgId: 'org-alpha' });
    titles.evictWorkspace(shared.id);
    await orgUpload.fail();

    // 3. `dropMissingWorkspace` when entering an ID absent from `workspace.workspaces` (m20/m20v),
    //    and `evictForEntered` on `missing` / `password` / `sso` during fresh & cached `enter()`.
    relist(workspace, shared.id, { ssoRequired: false, orgId: 'org-alpha' });
    await workspace.enter(shared.id);
    expect(await titles.seen(sharedCard.id)).toBe(true);
    const heldBeforeMissing = embed(sharedBoard.boardId);
    // Cached snapshot is remembered on leaving `shared`; re-entering `shared` runs `enterCachedWorkspace`,
    // where a 403/401 refusal exercises `evictForEntered`.
    await workspace.enter(own.id);
    vi.spyOn(workspace.backend, 'boards').mockRejectedValueOnce(ssoAsked('org-alpha'));
    await workspace.enter(shared.id);
    expect(workspace.entered).toBe('sso');
    expect(heldBeforeMissing.isClosed()).toBe(true);

    // Entering an ID removed from `workspace.workspaces` while coming from another workspace
    // so `leave(..., true)` does not tear down `own`, isolating `caches.dropMissingWorkspace` (m20/m20v).
    await workspace.enter(own.id);
    const heldOwn2 = embed(ownBoard.boardId);
    relist(workspace, shared.id, { ssoRequired: false });
    await workspace.enter(shared.id);
    expect(heldOwn2.isClosed()).toBe(false);
    workspace.workspaces = workspace.workspaces.filter((ws) => ws.id !== own.id);
    await workspace.enter(own.id);
    expect(workspace.entered).toBe('missing');
    expect(heldOwn2.isClosed()).toBe(true);

    // 4. Calling `workspace.load()` again on a live `Workspace` clears embedded boards & closes ReferenceTitles (m04/m05/m22).
    await workspace.load();
    const { board: liveBoard, card: liveCard } = await boardAndCard(workspace);
    const heldLive = embed(liveBoard.boardId);
    expect(await titles.seen(liveCard.id)).toBe(true);
    await workspace.load();
    expect(heldLive.isClosed()).toBe(true);
    await areForgotten(workspace, [liveCard.id]);
  });

  it('PR #164 R1: pins #stampedWorkspaces while loading, close() #latest reset, and A -> locked -> A viewer scope turn', async () => {
    const { workspace, board, info, other } = await seeded();
    const { references } = workspace.backend;

    // 1. SF5: Start `to()` while `workspace.entered !== 'ready'` so `#allowedContainers` is empty
    // and only `#stampedWorkspaces` tracks `wsA`; switch to `wsB`, read in `wsB`, and prune `wsA`.
    const titles = referenceTitles(workspace);
    titles.evictWorkspace(info.id);
    workspace.entered = 'loading';
    const to = holdNext(vi.spyOn(references, 'to'));
    const loadingTo = titles.to(uuid('c501'));
    await workspace.enter(other.id);
    await areForgotten(workspace, [uuid('b1b1')]);
    relist(workspace, info.id, { passwordRequired: true });
    workspace.pruneWorkspaces();
    const staleLoadingHit = linked('c502', 'Stale While Loading', board.boardId);
    to.answer([staleLoadingHit]);
    await loadingTo;
    workspace.info = info;
    workspace.entered = 'ready';
    await areForgotten(workspace, [staleLoadingHit.id]);

    // 2. SF5: Chaining `search()` across `close()` returns `[]` instead of pre-close `#latest`.
    const priorHit = linked('c503', 'Stale While Loading', board.boardId);
    vi.spyOn(references, 'search').mockResolvedValueOnce([priorHit]);
    expect(await titles.search('prior')).toEqual([priorHit]);
    const superseded = titles.search('superseded');
    titles.close();
    expect(await superseded).toEqual([]);

    // 3. Nit 6: `viewing.open()` returns `true` when scope is locked (`''`), and `A -> '' -> A`
    // while `viewerChunk.load()` is pending cancels the pre-lock open via `#turn`.
    const load = vi.spyOn(viewerChunk, 'load');
    const roundTrip = holdNext(load);
    renderShellHost(workspace, routerAt({ workspaceId: info.id, boardId: board.boardId }));
    flushSync();
    const enters = (entered: 'password' | 'ready'): void => {
      workspace.entered = entered;
      flushSync();
    };

    // When locked (`entered = 'password'`), `viewing.open` refuses quietly (`true`, no fetch).
    enters('password');
    expect(await openFile('roundtrip.pdf')).toBe(true);
    expect(load).not.toHaveBeenCalled();
    expect(viewing.file).toBeUndefined();

    // Unlock (`entered = 'ready'`), start `viewing.open`, then lock & unlock (`A -> '' -> A`)
    // while `viewerChunk.load()` is in flight: `#turn` cancels the pre-lock open.
    enters('ready');
    const inFlightOpen = openFile('roundtrip.pdf');
    enters('password');
    enters('ready');
    roundTrip.answer(true);
    expect(await inFlightOpen).toBe(true);
    expect(viewing.file).toBeUndefined();
  });
});
