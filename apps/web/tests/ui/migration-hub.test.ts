import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import MigrationHubScreen, {
  type FolderPackResult,
} from '$lib/features/migration-hub/MigrationHubScreen.svelte';
import SoftLandingLaunchpad from '$lib/features/migration-hub/SoftLandingLaunchpad.svelte';
import { SOURCE_PILL_ORDER } from '$lib/features/migration-hub/concept-bridge.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { ContainerPlace } from '$lib/logic/urls.ts';
import { BackendError } from '$lib/state/backend.ts';
import type { PreparedMigrationUpload } from '$lib/state/migration-types.ts';

import {
  parseRoute,
  routePath,
  sameRoute,
  settled,
  workspaceIdOf,
} from '../../src/app/route-path.ts';
import { setup } from '../state/support.ts';

let resizeCallback: ((entries: ResizeObserverEntry[]) => void) | undefined;

beforeEach(() => {
  resizeCallback = undefined;
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(cb: (entries: ResizeObserverEntry[]) => void) {
        resizeCallback = cb;
      }
      observe = vi.fn();
      unobserve = vi.fn();
      disconnect = vi.fn();
    },
  );
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe('Soft-Landing Migration Wizard Hub (/w/{workspaceId}/migrate)', () => {
  it('parses, normalizes, and formats /w/{workspaceId}/migrate cleanly', () => {
    const parsed = parseRoute('/w/ws-42/migrate', '');
    expect(parsed).toEqual({ kind: 'migrate', workspaceId: 'ws-42' });
    expect(workspaceIdOf(parsed)).toBe('ws-42');
    expect(settled({ kind: 'migrate', workspaceId: 'ws-42' })).toEqual(parsed);
    expect(routePath(parsed, '')).toBe('/w/ws-42/migrate');
    expect(routePath(parsed, 'app')).toBe('/app/w/ws-42/migrate');
    expect(sameRoute(parsed, { kind: 'migrate', workspaceId: 'ws-42' })).toBe(true);
    expect(parseRoute('/w/ws-42/migrate/extra', '')).toEqual({ kind: 'unknown' });
  });

  it('switches concept bridge pills before upload, adapts layout, maps authors, and opens Launchpad', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const sharedWs = workspace.workspaces.find((ws) => ws.kind !== 'personal');
    expect(sharedWs).toBeDefined();
    const wsId = sharedWs?.id ?? '';
    await workspace.enter(wsId);

    const teammate = [...world.users.values()].find((u) => u.id !== workspace.me?.id);
    expect(teammate).toBeDefined();

    const openedPlaces: ContainerPlace[] = [];
    const onOpenContainer = vi.fn((place: ContainerPlace) => {
      openedPlaces.push(place);
    });

    render(MigrationHubScreen, {
      props: {
        workspace,
        workspaceId: wsId,
        containerHref: (place: ContainerPlace) =>
          `/w/${place.workspaceId}/${place.kind}s/${place.id}`,
        onOpenContainer,
      },
    });

    const pageEl = screen.getByTestId('migration-hub-page');
    expect(pageEl).toHaveAttribute('data-layout', 'stacked');
    resizeCallback?.([{ contentRect: { width: 1000, height: 800 } } as ResizeObserverEntry]);
    await waitFor(() => {
      expect(pageEl).toHaveAttribute('data-layout', 'two-pane');
    });
    resizeCallback?.([{ contentRect: { width: 1600, height: 900 } } as ResizeObserverEntry]);
    await waitFor(() => {
      expect(pageEl).toHaveAttribute('data-layout', 'wide');
    });

    // All 6 source concept bridge pills render and update the 1:1 concept table before upload.
    for (const key of SOURCE_PILL_ORDER) {
      expect(screen.getByTestId(`bridge-pill-${key}`)).toBeInTheDocument();
    }
    await fireEvent.click(screen.getByTestId('bridge-pill-obsidian'));
    expect(screen.getByTestId('bridge-pill-obsidian')).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId('concept-bridge-table')).toHaveTextContent('Vault');
    expect(screen.getByTestId('concept-bridge-export')).toHaveTextContent('.zip');

    // Step 1 -> Step 2: upload a Trello JSON export with 2 cards and 2 external authors.
    const trelloPayload = JSON.stringify({
      name: 'Sprint Roadmap',
      members: [
        {
          id: 'ext-1',
          fullName: teammate?.displayName ?? 'Teammate',
          username: teammate?.username ?? 'teammate',
          email: teammate?.email ?? 'teammate@example.test',
        },
        {
          id: 'ext-2',
          fullName: 'External Contractor',
          username: 'contractor',
        },
      ],
      cards: [
        {
          id: 'c1',
          name: 'Ship Soft Landing',
          closed: false,
          attachments: [{ url: 'https://x.test/a.png' }],
        },
        { id: 'c2', name: 'Verify Launchpad', closed: false, attachments: [] },
      ],
    });
    const file = new File([trelloPayload], 'sprint-roadmap.json', { type: 'application/json' });
    const fileInput = screen.getByTestId('migration-file-input');
    await fireEvent.change(fileInput, { target: { files: [file] } });

    await waitFor(() => {
      expect(screen.getByTestId('migration-preview-step')).toBeInTheDocument();
    });

    // Auto-selects the Trello · Jira · Linear concept bridge pill & shows counts + author mapper.
    expect(screen.getByTestId('bridge-pill-trello_jira_linear')).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    expect(screen.getByTestId('migration-detected-product')).toHaveTextContent('Trello');
    expect(screen.getByTestId('migration-estimated-items')).toHaveTextContent('2');
    expect(screen.getByTestId('migration-attachment-count')).toHaveTextContent('1');
    expect(screen.getByTestId('migration-author-mapper')).toBeInTheDocument();

    const selects = screen.getAllByTestId<HTMLSelectElement>('migration-author-select');
    expect(selects).toHaveLength(2);
    expect(selects[0]?.value).toBe(teammate?.id);
    expect(selects[1]?.value).toBe('');

    // Step 2 -> Step 3: commit and verify Soft-Landing Launchpad 1-click container link & tips.
    await fireEvent.click(screen.getByTestId('migration-commit-button'));
    await waitFor(() => {
      expect(screen.getByTestId('migration-launchpad')).toBeInTheDocument();
    });

    const link = screen.getByTestId('launchpad-container-link');
    expect(link).toHaveTextContent('Sprint Roadmap');
    expect(screen.getAllByTestId('launchpad-tip-item')).toHaveLength(3);
    // The cards counted are the cards made: the board holds them, and a view to show them.
    const made = [...world.containers.values()].find((c) => c.title === 'Sprint Roadmap');
    const blocks = world.blocksOf(made?.id ?? '');
    expect(blocks.filter((b) => b.type === 'card').map((b) => b.title)).toEqual(
      expect.arrayContaining(['Ship Soft Landing', 'Verify Launchpad']),
    );
    expect(blocks.filter((b) => b.type === 'view')).toHaveLength(1);
    expect(screen.getByTestId('launchpad-counts')).toHaveTextContent('2');

    await fireEvent.click(link);
    expect(onOpenContainer).toHaveBeenCalledTimes(1);
    expect(openedPlaces[0]?.kind).toBe('board');
  });

  it('skips the team author mapper cleanly in a personal space', async () => {
    const { workspace } = setup();
    await workspace.load();
    const personalWs = workspace.workspaces.find((ws) => ws.kind === 'personal');
    expect(personalWs).toBeDefined();
    const personalId = personalWs?.id ?? '';
    await workspace.enter(personalId);

    render(MigrationHubScreen, {
      props: {
        workspace,
        workspaceId: personalId,
        containerHref: () => '/',
        onOpenContainer: vi.fn(),
      },
    });

    const trelloPayload = JSON.stringify({
      name: 'Personal Tasks',
      members: [{ id: 'ext-1', fullName: 'Solo Author', username: 'solo' }],
      cards: [{ id: 'c1', name: 'Read notes', closed: false }],
    });
    const file = new File([trelloPayload], 'personal.json', { type: 'application/json' });
    const input = screen.getByTestId('migration-file-input');
    await fireEvent.change(input, { target: { files: [file] } });
    await screen.findByTestId('migration-preview-step');
    expect(screen.queryByTestId('migration-author-mapper')).toBeNull();

    // Nor after the import: the report is told whose space it is, which keeps a diary out of it.
    await fireEvent.click(screen.getByTestId('migration-commit-button'));
    await screen.findByTestId('launchpad-check-spaces');
    expect(screen.queryByTestId('launchpad-check-authors')).toBeNull();
  });

  it('lists all non-guest members beyond 10, excludes guests, and never submits hidden suggestions', async () => {
    const { workspace, world } = setup();
    for (let i = 1; i <= 12; i += 1) {
      const id = `u-extra-${i}`;
      world.users.set(id, {
        id,
        username: `member${i}`,
        displayName: `Member ${i}`,
        email: `member${i}@example.test`,
        isAdmin: false,
        createdAt: 1,
        updatedAt: 1,
      });
      world.workspaceMembers.add(id);
    }
    const guestId = 'u-guest-only';
    world.users.set(guestId, {
      id: guestId,
      username: 'guest_user',
      displayName: 'Guest Person',
      email: 'guest@example.test',
      isAdmin: false,
      createdAt: 1,
      updatedAt: 1,
    });
    world.workspaceMembers.add(guestId);
    world.workspaceGuests.add(guestId);

    await workspace.load();
    const sharedWs = workspace.workspaces.find((ws) => ws.kind !== 'personal');
    const wsId = sharedWs?.id ?? '';
    await workspace.enter(wsId);

    // Even if workspaceUsers includes the Guest (as server directory search does), the author mapper
    // must use `availableMembers` from `/migrations/inspect` (all >10 non-guests, zero guests).
    expect(workspace.workspaceUsers.some((u) => u.id === guestId)).toBe(true);

    render(MigrationHubScreen, {
      props: {
        workspace,
        workspaceId: wsId,
        containerHref: (place: ContainerPlace) =>
          `/w/${place.workspaceId}/${place.kind}s/${place.id}`,
        onOpenContainer: vi.fn(),
      },
    });

    const trelloPayload = JSON.stringify({
      name: 'Large Team Board',
      members: [
        {
          id: 'ext-12',
          fullName: 'Member 12',
          username: 'member12',
          email: 'member12@example.test',
        },
        { id: 'ext-guest', fullName: 'Guest Person', username: 'guest_user' },
      ],
      cards: [{ id: 'c1', name: 'Ship It', closed: false }],
    });
    await fireEvent.change(screen.getByTestId('migration-file-input'), {
      target: { files: [new File([trelloPayload], 'large.json', { type: 'application/json' })] },
    });

    await waitFor(() => {
      expect(screen.getByTestId('migration-author-mapper')).toBeInTheDocument();
    });

    const selects = screen.getAllByTestId<HTMLSelectElement>('migration-author-select');
    expect(selects).toHaveLength(2);
    const optionValues = Array.from(selects[0]?.options ?? []).map((opt) => opt.value);
    expect(optionValues).toContain('u-extra-12');
    expect(optionValues).not.toContain(guestId);
    expect(selects[0]?.value).toBe('u-extra-12');
    expect(selects[1]?.value).toBe('');
  });

  it('guards folder pack unmount, active commit destroy, 429 retry, refresh failure, and dropzone polish', async () => {
    const { workspace } = setup();
    await workspace.load();
    const sharedWs = workspace.workspaces.find((ws) => ws.kind !== 'personal');
    const wsId = sharedWs?.id ?? '';
    await workspace.enter(wsId);

    const api = await workspace.backend.migrations?.();
    expect(api).toBeDefined();
    if (!api) return;

    // 1) Unmount while packFolder is still resolving must not call uploadAndInspect.
    let resolvePack: ((result: FolderPackResult) => void) | undefined;
    const uploadSpy = vi.spyOn(api, 'uploadAndInspect');
    const firstRender = render(MigrationHubScreen, {
      props: {
        workspace,
        workspaceId: wsId,
        containerHref: (place: ContainerPlace) =>
          `/w/${place.workspaceId}/${place.kind}s/${place.id}`,
        onOpenContainer: vi.fn(),
        packFolder: () =>
          new Promise<FolderPackResult>((resolve) => {
            resolvePack = resolve;
          }),
      },
    });
    await fireEvent.click(screen.getByTestId('bridge-pill-obsidian'));
    const folderInput = screen.getByTestId('migration-folder-input');
    const dummy = new File(['# note'], 'note.md', { type: 'text/markdown' });
    await fireEvent.change(folderInput, { target: { files: [dummy] } });
    firstRender.unmount();
    resolvePack?.(new File(['{}'], 'vault.zip', { type: 'application/zip' }));
    await Promise.resolve();
    expect(uploadSpy).not.toHaveBeenCalled();
    uploadSpy.mockRestore();

    // 2) Child-hover ondragleave keeps dropzone active; 429/400 preserves Step 2; refresh failure keeps Launchpad.
    const commitSpy = vi.spyOn(api, 'commit');
    commitSpy.mockRejectedValueOnce(
      new BackendError(429, { detail: 'an import is running', reason: 'import_running' }),
    );
    const refreshSpy = vi
      .spyOn(workspace, 'refreshContainers')
      .mockRejectedValueOnce(new BackendError(500, { detail: 'transient refresh error' }));

    const secondRender = render(MigrationHubScreen, {
      props: {
        workspace,
        workspaceId: wsId,
        containerHref: (place: ContainerPlace) =>
          `/w/${place.workspaceId}/${place.kind}s/${place.id}`,
        onOpenContainer: vi.fn(),
      },
    });

    const dropzone = screen.getByTestId('migration-dropzone');
    await fireEvent.dragOver(dropzone);
    expect(dropzone.className).toContain('border-primary');
    const childParagraph = dropzone.querySelector('p');
    expect(childParagraph).not.toBeNull();
    await fireEvent(
      dropzone,
      new MouseEvent('dragleave', { bubbles: true, relatedTarget: childParagraph }),
    );
    expect(dropzone.className).toContain('border-primary');
    await fireEvent(
      dropzone,
      new MouseEvent('dragleave', { bubbles: true, relatedTarget: document.body }),
    );
    expect(dropzone.className).not.toContain('border-primary');

    // Progress bar carries accessible aria-label while inspecting.
    let resolveInspect: ((value: PreparedMigrationUpload) => void) | undefined;
    const realUpload = api.uploadAndInspect.bind(api);
    const pendingInspect = vi.spyOn(api, 'uploadAndInspect').mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveInspect = resolve;
        }),
    );
    const file = new File(
      [JSON.stringify({ name: 'Retry Board', cards: [{ id: 'c1', name: 'Card', closed: false }] })],
      'retry.json',
      { type: 'application/json' },
    );
    await fireEvent.change(screen.getByTestId('migration-file-input'), {
      target: { files: [file] },
    });
    const progressEl = await screen.findByRole('progressbar');
    expect(progressEl).toHaveAccessibleName(/retry\.json/);
    const prepared = await realUpload(wsId, file);
    resolveInspect?.(prepared);
    pendingInspect.mockRestore();

    await waitFor(() => {
      expect(screen.getByTestId('migration-preview-step')).toBeInTheDocument();
    });

    // First commit rejects with 429 -> Step 2 preview stays mounted so the user can retry.
    await fireEvent.click(screen.getByTestId('migration-commit-button'));
    await waitFor(() => {
      expect(screen.getByTestId('migration-error')).toHaveTextContent(m.import_problem_busy());
    });
    expect(screen.getByTestId('migration-preview-step')).toBeInTheDocument();

    // Second commit succeeds even though refreshContainers rejects -> Launchpad stays visible!
    await fireEvent.click(screen.getByTestId('migration-commit-button'));
    await waitFor(() => {
      expect(screen.getByTestId('migration-launchpad')).toBeInTheDocument();
    });
    expect(screen.getByTestId('launchpad-container-link')).toHaveTextContent('Retry Board');
    secondRender.unmount();

    // 3) Unmounting while commit is actively in flight must NOT call discardUpload.
    const discardSpy = vi.spyOn(api, 'discardUpload');
    commitSpy.mockImplementationOnce(
      () =>
        new Promise(() => {
          /* intentionally unsettled to simulate in-flight commit */
        }),
    );
    const thirdRender = render(MigrationHubScreen, {
      props: {
        workspace,
        workspaceId: wsId,
        containerHref: () => '/',
        onOpenContainer: vi.fn(),
      },
    });
    await fireEvent.change(screen.getByTestId('migration-file-input'), {
      target: { files: [file] },
    });
    await waitFor(() => {
      expect(screen.getByTestId('migration-preview-step')).toBeInTheDocument();
    });
    await fireEvent.click(screen.getByTestId('migration-commit-button'));
    thirdRender.unmount();
    expect(discardSpy).not.toHaveBeenCalled();

    commitSpy.mockRestore();
    refreshSpy.mockRestore();
    discardSpy.mockRestore();
  });

  it('refuses a Trello export of the wrong shape and a format the memory backend cannot read', async () => {
    const { workspace } = setup();
    await workspace.load();
    const wsId = workspace.workspaces.find((ws) => ws.kind !== 'personal')?.id ?? '';
    const api = await workspace.backend.migrations?.();
    if (!api) throw new Error('the memory backend migrates');
    for (const text of ['{"cards":{}}', 'null', '{"members":[1]}']) {
      const file = new File([text], 'board.json', { type: 'application/json' });
      await expect(api.uploadAndInspect(wsId, file)).rejects.toMatchObject({ status: 400 });
    }
    const vault = await api.uploadAndInspect(wsId, new File(['x'], 'vault.zip'));
    await expect(api.commit(wsId, { uploadId: vault.uploadId })).rejects.toMatchObject({
      status: 422,
    });
  });

  it('fails a refresh asked for when the containers cannot be read', async () => {
    const { workspace, backend } = setup();
    await workspace.load();
    await workspace.enter(workspace.workspaces.find((ws) => ws.kind !== 'personal')?.id ?? '');
    backend.failNext('boards', new BackendError(500, { detail: 'the list is down' }));
    await expect(workspace.refreshContainers()).rejects.toMatchObject({ status: 500 });
    await expect(workspace.refreshContainers()).resolves.toBeUndefined();
  });

  it('shows the authors twenty at a time, each with every member to pick', async () => {
    const { workspace } = setup();
    await workspace.load();
    const wsId = workspace.workspaces.find((ws) => ws.kind !== 'personal')?.id ?? '';
    await workspace.enter(wsId);
    render(MigrationHubScreen, {
      props: {
        workspace,
        workspaceId: wsId,
        containerHref: (place: ContainerPlace) => `/w/${place.workspaceId}/${place.id}`,
        onOpenContainer: vi.fn(),
      },
    });
    const members = Array.from({ length: 25 }, (_, i) => ({ id: `x${i}`, fullName: `Ext ${i}` }));
    const payload = JSON.stringify({ name: 'Crowd', members, cards: [] });
    await fireEvent.change(screen.getByTestId('migration-file-input'), {
      target: { files: [new File([payload], 'crowd.json', { type: 'application/json' })] },
    });
    await waitFor(() => {
      expect(screen.getAllByTestId('migration-author-select')).toHaveLength(20);
    });
    await fireEvent.click(screen.getByTestId('migration-authors-more'));
    expect(screen.getAllByTestId('migration-author-select')).toHaveLength(25);
    expect(screen.queryByTestId('migration-authors-more')).toBeNull();
  });

  it('says on the Launchpad how many members were left out and notices were omitted', () => {
    render(SoftLandingLaunchpad, {
      props: {
        workspaceId: 'ws-1',
        workspaceName: 'Studio',
        inspection: { targetModules: ['board'], detectedAuthors: [] },
        ownSpace: false,
        result: {
          summary: {
            format: 'fvoci',
            imported: { boards: 1, wikis: 0, cards: 0, pages: 0, comments: 0, files: 0 },
            membersLeftOut: 2,
            containerIds: [],
            skipped: [],
            warnings: [],
            warningsOmitted: 3,
          },
          createdContainers: [],
          detectedFormat: 'fvoci',
          sourceProduct: 'FVOCI Archive',
          conceptBridgeKey: 'fvoci',
        },
        containerHref: () => '/',
        onOpenContainer: vi.fn(),
        onImportAnother: vi.fn(),
      },
    });
    expect(screen.getByTestId('launchpad-left-out')).toHaveTextContent('not in Studio: 2.');
    expect(screen.getByTestId('launchpad-warnings-omitted')).toHaveTextContent('3');
  });
});
