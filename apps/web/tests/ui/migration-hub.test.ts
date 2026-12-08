import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import MigrationHubScreen from '$lib/features/migration-hub/MigrationHubScreen.svelte';
import { SOURCE_PILL_ORDER } from '$lib/features/migration-hub/concept-bridge.ts';
import type { ContainerPlace } from '$lib/logic/urls.ts';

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
        containerHref: (place: ContainerPlace) =>
          `/w/${place.workspaceId}/${place.kind}s/${place.id}`,
        onOpenContainer: vi.fn(),
      },
    });

    const trelloPayload = JSON.stringify({
      name: 'Personal Tasks',
      members: [{ id: 'ext-1', fullName: 'Solo Author', username: 'solo' }],
      cards: [{ id: 'c1', name: 'Read notes', closed: false }],
    });
    const file = new File([trelloPayload], 'personal.json', { type: 'application/json' });
    await fireEvent.change(screen.getByTestId('migration-file-input'), {
      target: { files: [file] },
    });

    await waitFor(() => {
      expect(screen.getByTestId('migration-preview-step')).toBeInTheDocument();
    });
    expect(screen.queryByTestId('migration-author-mapper')).toBeNull();
  });
});
