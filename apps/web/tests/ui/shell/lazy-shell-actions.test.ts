/**
 * Regression tests for lazy shell action chunks:
 * - `makeNew` and `Sidebar`'s `openFirstDiary` capture the destination workspace
 *   before awaiting dynamic `import()`, so switching workspaces while a chunk
 *   loads never creates a container in the newly entered workspace or yanks the
 *   reader back.
 * - Chunk-load failures in `makeNew`, `Sidebar.openFirstDiary`, and
 *   `exportActions` (`container-export.ts`) route through `loadModule`
 *   (`noteChunkFailure` + `workspace.report('load', error)`) without silently
 *   dropping clicks or finished exports.
 */
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';

import type { ContainerPlace } from '$lib/logic/urls.ts';
import { isOwnSpace } from '$lib/state/backend.ts';

beforeAll(async () => {
  // Warm Vite's transform cache once before isolated `vi.resetModules()` tests run.
  await Promise.all([
    import('../../state/support.ts'),
    import('$lib/features/shell/new-container.ts'),
    import('$lib/features/shell/Sidebar.svelte'),
    import('$lib/features/shell/container-export.ts'),
  ]);
}, 30_000);

interface Deferred<T = void> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason?: unknown) => void;
}

function deferred<T = void>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const hrefOf = (container: ContainerPlace): string => `/w/${container.workspaceId}/${container.id}`;

let unmountActive: (() => void) | undefined;

afterEach(() => {
  unmountActive?.();
  unmountActive = undefined;
  document.body.replaceChildren();
  vi.restoreAllMocks();
  vi.doUnmock('$lib/state/wiki-parts.ts');
  vi.doUnmock('$lib/state/course-parts.ts');
  vi.doUnmock('$lib/state/diary.svelte.ts');
  vi.doUnmock('$lib/save.ts');
  vi.doUnmock('$lib/state/workspace-sync.ts');
  vi.resetModules();
});

describe('workspace-switch safety across deferred container-creator imports', () => {
  it('targets the original workspace for wiki, course, and diary when the workspace switches while the chunk is pending', async () => {
    const wikiGate = deferred();
    const courseGate = deferred();
    const diaryGate = deferred();

    vi.resetModules();
    const [{ setup }, actualWiki, actualCourse, actualDiary] = await Promise.all([
      import('../../state/support.ts'),
      vi.importActual('$lib/state/wiki-parts.ts'),
      vi.importActual('$lib/state/course-parts.ts'),
      vi.importActual('$lib/state/diary.svelte.ts'),
    ]);
    vi.doMock('$lib/state/wiki-parts.ts', async () => {
      await wikiGate.promise;
      return actualWiki;
    });
    vi.doMock('$lib/state/course-parts.ts', async () => {
      await courseGate.promise;
      return actualCourse;
    });
    vi.doMock('$lib/state/diary.svelte.ts', async () => {
      await diaryGate.promise;
      return actualDiary;
    });

    const { makeNew } = await import('$lib/features/shell/new-container.ts');
    const { workspace, backend } = setup([]);
    await workspace.load();

    const shared = workspace.workspaces.find((one) => !isOwnSpace(one));
    const own = workspace.workspaces.find(isOwnSpace);
    if (!shared || !own) throw new Error('expected both shared and own workspaces');

    // 1. Wiki: start in shared, switch to own while `wiki-parts.ts` is loading.
    await workspace.enter(shared.id);
    const wikiSpy = vi.spyOn(backend.wiki, 'createWiki');
    const pendingWiki = makeNew(workspace, 'wiki', { title: 'Team Wiki', visibility: 'open' });
    await workspace.enter(own.id);
    wikiGate.resolve();
    const madeWiki = await pendingWiki;
    expect(madeWiki?.workspaceId).toBe(shared.id);
    expect(wikiSpy).toHaveBeenCalledTimes(1);
    expect(wikiSpy).toHaveBeenCalledWith(
      shared.id,
      expect.objectContaining({ title: 'Team Wiki' }),
    );
    expect(workspace.containers.some((c) => c.id === madeWiki?.id)).toBe(false);

    // 2. Course: start in shared, switch to own while `course-parts.ts` is loading.
    await workspace.enter(shared.id);
    const courseSpy = vi.spyOn(backend.course, 'createCourse');
    const pendingCourse = makeNew(workspace, 'course', { title: 'Math 101', visibility: 'open' });
    await workspace.enter(own.id);
    courseGate.resolve();
    const madeCourse = await pendingCourse;
    expect(madeCourse?.workspaceId).toBe(shared.id);
    expect(courseSpy).toHaveBeenCalledTimes(1);
    expect(courseSpy).toHaveBeenCalledWith(
      shared.id,
      expect.objectContaining({ title: 'Math 101' }),
    );
    expect(workspace.containers.some((c) => c.id === madeCourse?.id)).toBe(false);

    // 3. Diary: start in own space, switch to shared while `diary.svelte.ts` is loading.
    await workspace.enter(own.id);
    const diarySpy = vi.spyOn(backend.diary, 'createDiary');
    const pendingDiary = makeNew(workspace, 'diary', { title: '2026', visibility: 'private' });
    await workspace.enter(shared.id);
    diaryGate.resolve();
    const madeDiary = await pendingDiary;
    expect(madeDiary?.workspaceId).toBe(own.id);
    expect(diarySpy).toHaveBeenCalledTimes(1);
    expect(diarySpy).toHaveBeenCalledWith(own.id, { title: '2026' });
    expect(workspace.containers.some((c) => c.id === madeDiary?.id)).toBe(false);
  });

  it('captures workspace and starts the first-diary guard in Sidebar before awaiting diary.svelte.ts', async () => {
    const diaryGate = deferred();
    vi.resetModules();
    const actualDiary = await vi.importActual('$lib/state/diary.svelte.ts');
    vi.doMock('$lib/state/diary.svelte.ts', async () => {
      await diaryGate.promise;
      return actualDiary;
    });

    const { setup, settle } = await import('../../state/support.ts');
    const { fireEvent, render, screen, waitFor } = await import('@testing-library/svelte');
    const { default: Sidebar } = await import('$lib/features/shell/Sidebar.svelte');
    const { workspace, backend } = setup([]);
    await workspace.load();

    const shared = workspace.workspaces.find((one) => !isOwnSpace(one));
    const own = workspace.workspaces.find(isOwnSpace);
    if (!shared || !own) throw new Error('expected both shared and own workspaces');

    await workspace.enter(own.id);
    const diarySpy = vi.spyOn(backend.diary, 'createDiary');
    const onOpenContainer = vi.fn();

    const mounted = render(Sidebar, {
      props: {
        workspace,
        containerId: undefined,
        containerHref: hrefOf,
        beside: true,
        onOpenContainer,
        onClose: vi.fn(),
        onAddBoard: vi.fn(),
        onOpenSettings: vi.fn(),
      },
    });
    unmountActive = mounted.unmount;

    const button = screen.getByTestId('open-diary');
    // Double-click while chunk is pending: second click is guarded by in-flight flag.
    await fireEvent.click(button);
    await fireEvent.click(button);
    // Switch to the shared workspace before the diary chunk resolves.
    await workspace.enter(shared.id);
    diaryGate.resolve();
    await waitFor(() => {
      expect(diarySpy).toHaveBeenCalledTimes(1);
    });
    await settle();

    expect(diarySpy).toHaveBeenCalledWith(own.id, { ifNone: true });
    // User left own space before the chunk resolved, so `whileHere` does not yank them back.
    expect(onOpenContainer).not.toHaveBeenCalled();
    expect(workspace.containers.some((c) => c.kind === 'diary')).toBe(false);
  });
});

describe('chunk-load failure recovery and reporting on shell click paths', () => {
  it('routes makeNew and Sidebar.openFirstDiary import failures through loadModule and workspace.report', async () => {
    let failDiary = true;
    vi.resetModules();
    const actualDiary = await vi.importActual('$lib/state/diary.svelte.ts');
    vi.doMock('$lib/state/course-parts.ts', () =>
      Promise.reject(new Error('course chunk unavailable')),
    );
    vi.doMock('$lib/state/diary.svelte.ts', () => {
      if (failDiary) return Promise.reject(new Error('diary chunk unavailable'));
      return actualDiary;
    });

    const { setup } = await import('../../state/support.ts');
    const { fireEvent, render, screen, waitFor } = await import('@testing-library/svelte');
    const { staleBuild } = await import('$lib/chunk-reload.svelte.ts');
    const { makeNew } = await import('$lib/features/shell/new-container.ts');
    const { default: Sidebar } = await import('$lib/features/shell/Sidebar.svelte');

    const { workspace } = setup([]);
    await workspace.load();
    const own = workspace.workspaces.find(isOwnSpace);
    if (!own) throw new Error('expected own space');
    await workspace.enter(own.id);

    const staleSpy = vi.spyOn(staleBuild, 'check').mockResolvedValue(false);
    const reportSpy = vi.spyOn(workspace, 'report');

    // 1. makeNew('course') reports the load failure instead of rejecting silently.
    const madeCourse = await makeNew(workspace, 'course', { title: 'Physics', visibility: 'open' });
    expect(madeCourse).toBeUndefined();
    expect(staleSpy).toHaveBeenCalledTimes(1);
    expect(reportSpy).toHaveBeenCalledWith('load', expect.any(Error));

    // 2. Sidebar.openFirstDiary reports failure and recovers cleanly on retry.
    staleSpy.mockClear();
    reportSpy.mockClear();
    const onOpenContainer = vi.fn();
    const mounted = render(Sidebar, {
      props: {
        workspace,
        containerId: undefined,
        containerHref: hrefOf,
        beside: true,
        onOpenContainer,
        onClose: vi.fn(),
        onAddBoard: vi.fn(),
        onOpenSettings: vi.fn(),
      },
    });
    unmountActive = mounted.unmount;

    await fireEvent.click(screen.getByTestId('open-diary'));
    await waitFor(() => {
      expect(reportSpy).toHaveBeenCalledWith('load', expect.any(Error));
    });
    expect(staleSpy).toHaveBeenCalledTimes(1);
    expect(onOpenContainer).not.toHaveBeenCalled();

    // Once the chunk recovers, clicking again opens the diary normally.
    failDiary = false;
    await fireEvent.click(screen.getByTestId('open-diary'));
    await waitFor(() => {
      expect(onOpenContainer).toHaveBeenCalledTimes(1);
    });
  });

  it('reports chunk-load failures in container-export actions before running transfers', async () => {
    vi.resetModules();
    // Load `support.ts` (`MemoryBackend`) before mocking `$lib/save.ts`, because
    // `memory/files.ts` imports `cleanFilename` from `$lib/save.ts`.
    const { setup } = await import('../../state/support.ts');
    const { waitFor } = await import('@testing-library/svelte');
    const { staleBuild } = await import('$lib/chunk-reload.svelte.ts');
    const { workspace, backend, world } = setup([]);
    await workspace.load();

    const wiki = await backend.wiki.createWiki(world.workspace.id, {
      title: 'Docs',
      visibility: 'open',
    });
    workspace.receiveContainer(wiki);

    vi.doMock('$lib/save.ts', () => Promise.reject(new Error('save chunk drop')));
    const { exportActions } = await import('$lib/features/shell/container-export.ts');

    const staleSpy = vi.spyOn(staleBuild, 'check').mockResolvedValue(false);
    const reportSpy = vi.spyOn(workspace, 'report');
    const archiveSpy = vi.spyOn(workspace, 'exportContainer');
    const vaultSpy = vi.fn(() => Promise.resolve({ bytes: new Blob(['vault']), name: 'docs.zip' }));
    Object.defineProperty(backend.knowledge, 'exportVault', {
      value: vaultSpy,
      configurable: true,
    });
    const markdownSpy = vi.spyOn(backend.markdown, 'exportContainer');

    const actions = exportActions(workspace, { id: wiki.id, kind: 'wiki' });
    for (const id of ['export', 'export-markdown', 'export-vault']) {
      const action = actions.find((one) => one.id === id);
      expect(action?.run, `missing ${id} action`).toBeDefined();
      staleSpy.mockClear();
      reportSpy.mockClear();
      action?.run?.();
      await waitFor(() => {
        expect(reportSpy).toHaveBeenCalledWith('load', expect.any(Error));
      });
      expect(staleSpy).toHaveBeenCalled();
    }
    expect(archiveSpy).not.toHaveBeenCalled();
    expect(markdownSpy).not.toHaveBeenCalled();
    expect(vaultSpy).not.toHaveBeenCalled();
  });
});
