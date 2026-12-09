import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import MigrationHubScreen from '$lib/features/migration-hub/MigrationHubScreen.svelte';
import {
  academicFormatOf,
  focusNextMigration,
  takeMigrationFocus,
} from '$lib/features/migration-hub/migration-focus.ts';
import type { ContainerPlace } from '$lib/logic/urls.ts';

import { setup } from '../state/support.ts';
import QuickImportHarness from './migration-hub/QuickImportHarness.svelte';

beforeEach(() => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe = vi.fn();
      unobserve = vi.fn();
      disconnect = vi.fn();
    },
  );
});

afterEach(() => {
  cleanup();
  takeMigrationFocus();
  vi.unstubAllGlobals();
});

async function renderHub(): Promise<void> {
  const { workspace } = setup();
  await workspace.load();
  const shared = workspace.workspaces.find((ws) => ws.kind !== 'personal');
  const workspaceId = shared?.id ?? '';
  await workspace.enter(workspaceId);
  render(MigrationHubScreen, {
    props: {
      workspace,
      workspaceId,
      containerHref: (place: ContainerPlace) =>
        `/w/${place.workspaceId}/${place.kind}s/${place.id}`,
      onOpenContainer: vi.fn(),
    },
  });
}

describe('Migration Hub: academic & LMS formats', () => {
  it('takes the focus a quick-import link left once, and knows the academic formats', () => {
    expect(takeMigrationFocus()).toBeUndefined();
    focusNextMigration('anki');
    expect(takeMigrationFocus()).toBe('anki');
    expect(takeMigrationFocus()).toBeUndefined();
    expect(academicFormatOf('bibliography')).toBe('bibliography');
    expect(academicFormatOf('trello')).toBeUndefined();
    expect(academicFormatOf(undefined)).toBeUndefined();
  });

  it('opens on the academic bridge with the linked format marked, then starts plain', async () => {
    focusNextMigration('bibliography');
    await renderHub();
    expect(screen.getByTestId('bridge-pill-academic_lms')).toHaveAttribute('aria-pressed', 'true');
    const cards = screen.getByTestId('academic-format-cards');
    expect(cards.querySelectorAll('li')).toHaveLength(3);
    expect(screen.getByTestId('academic-format-bibliography')).toHaveAttribute(
      'aria-current',
      'true',
    );
    expect(screen.getByTestId('academic-format-anki')).not.toHaveAttribute('aria-current');
    expect(screen.getByTestId('academic-format-common_cartridge')).toHaveTextContent('.imscc');

    cleanup();
    await renderHub();
    expect(screen.getByTestId('bridge-pill-notion')).toHaveAttribute('aria-pressed', 'true');
    expect(screen.queryByTestId('academic-format-cards')).not.toBeInTheDocument();
  });

  it('marks the deck the dry run found and offers to keep its scheduling', async () => {
    await renderHub();
    const deck = new File([new Uint8Array([0x50, 0x4b, 0x03, 0x04])], 'vocab.apkg');
    await fireEvent.change(screen.getByTestId('migration-file-input'), {
      target: { files: [deck] },
    });
    await waitFor(() => {
      expect(screen.getByTestId('migration-preview-step')).toBeInTheDocument();
    });
    expect(screen.getByTestId('migration-detected-product')).toHaveTextContent('Anki');
    expect(screen.getByTestId('bridge-pill-academic_lms')).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId('academic-format-anki')).toHaveAttribute('aria-current', 'true');
    const keep = screen.getByTestId<HTMLInputElement>('migration-keep-scheduling');
    expect(keep.checked).toBe(true);
    await fireEvent.click(keep);
    expect(keep.checked).toBe(false);

    // Another file starts from the defaults, not from this deck's choices.
    await fireEvent.click(screen.getByTestId('migration-change-file'));
    await fireEvent.change(screen.getByTestId('migration-file-input'), {
      target: { files: [deck] },
    });
    await waitFor(() => {
      expect(screen.getByTestId('migration-preview-step')).toBeInTheDocument();
    });
    expect(screen.getByTestId<HTMLInputElement>('migration-keep-scheduling').checked).toBe(true);
  });

  it('leaves the keep-scheduling choice out for other formats', async () => {
    await renderHub();
    const json = new File(['{"name":"Board","cards":[]}'], 'board.json', {
      type: 'application/json',
    });
    await fireEvent.change(screen.getByTestId('migration-file-input'), {
      target: { files: [json] },
    });
    await waitFor(() => {
      expect(screen.getByTestId('migration-preview-step')).toBeInTheDocument();
    });
    expect(screen.queryByTestId('migration-keep-scheduling')).not.toBeInTheDocument();
  });

  it('links a module to the hub with its format, and leaves a modified click to the browser', async () => {
    const onOpen = vi.fn();
    render(QuickImportHarness, { props: { format: 'anki', href: '/w/ws-1/migrate', onOpen } });
    const link = screen.getByTestId('quick-import-anki');
    expect(link).toHaveAttribute('href', '/w/ws-1/migrate');
    expect(link).toHaveTextContent('.apkg');

    await fireEvent.click(link, { ctrlKey: true });
    expect(onOpen).not.toHaveBeenCalled();
    expect(takeMigrationFocus()).toBeUndefined();

    await fireEvent.click(link);
    expect(onOpen).toHaveBeenCalledTimes(1);
    expect(takeMigrationFocus()).toBe('anki');
  });

  it('draws no link where no hub opens', () => {
    render(QuickImportHarness, {
      props: { format: 'common_cartridge', href: undefined, onOpen: vi.fn() },
    });
    expect(screen.queryByTestId('quick-import-common_cartridge')).not.toBeInTheDocument();
  });
});
