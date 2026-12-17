/**
 * Trip `.xlsx` workbook UI relocation and title adoption:
 * - `TemplatePicker` renders uniform container cards without detached Trip `.xlsx` controls,
 * - `TripHead` exposes `"Files & workbook"` menu items and the dismissible empty-trip quick-start bar,
 * - `MemoryTrips.importXlsx` / `replaceXlsx` handle unrenamed template filenames and untitled adoption.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { createRawSnippet, tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import TemplatePicker from '$lib/features/shell/TemplatePicker.svelte';
import TripHead from '$lib/features/trip/TripHead.svelte';
import { examine } from '$lib/file-viewer/formats.ts';
import { storedPart, zipEntries } from '$lib/file-viewer/zip-directory.ts';
import * as saveModule from '$lib/save.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import { providePeople } from '$lib/state/people.ts';
import type { People, WorkspaceMember } from '$lib/state/people-types.ts';
import type { Teams } from '$lib/state/team-types.ts';
import { TripStore } from '$lib/state/trip.svelte.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

import { readWorkbook } from '../../../src/viewer-frame/xlsx-read.ts';

function crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (const byte of bytes) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit += 1) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

async function openDropdown(trigger: HTMLElement): Promise<void> {
  await fireEvent.pointerDown(trigger, { button: 0, ctrlKey: false, pointerType: 'mouse' });
  await fireEvent.click(trigger, { detail: 1 });
  await tick();
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

async function makeWorkspace() {
  const { world, readerId } = seedWorld([]);
  const backend = new MemoryBackend(world, readerId);
  const workspace = new Workspace({ backend, locale: () => 'en' });
  await workspace.load(world.workspace.id);
  const otherId = [...world.workspaceMembers].find((id) => id !== readerId);
  if (!otherId) throw new Error('expected teammate');
  const otherUser = world.users.get(otherId);
  if (!otherUser) throw new Error('expected teammate user');
  const members: WorkspaceMember[] = [
    {
      userId: readerId,
      username: workspace.me?.username ?? 'me',
      displayName: workspace.me?.displayName ?? 'Me',
      role: 'admin',
      assignableRoles: ['admin'],
    },
    {
      userId: otherId,
      username: otherUser.username,
      displayName: otherUser.displayName,
      role: 'member',
      assignableRoles: ['admin', 'member', 'guest'],
    },
  ];
  const teams: Teams = {
    list: () => Promise.resolve([]),
    create: vi.fn(),
    rename: vi.fn(),
    delete: vi.fn(),
    addMember: vi.fn(),
    removeMember: vi.fn(),
    onContainer: () => Promise.resolve([]),
    assign: vi.fn(),
    unassign: vi.fn(),
  };
  providePeople(workspace, {
    people: { members: () => Promise.resolve(members), teams } as Partial<People> as People,
    inviteLink: (token) => token,
  });
  return { world, backend, workspace, otherId };
}

async function makeEmptyTrip(title = '') {
  const ctx = await makeWorkspace();
  const trips = await ctx.backend.trips();
  const container = await trips.createTrip(ctx.world.workspace.id, {
    title,
    visibility: 'open',
  });
  const store = new TripStore(ctx.backend, ctx.world.workspace.id, container.id);
  await store.load();
  const snapshot = store.snapshot;
  if (!snapshot) throw new Error('expected loaded trip snapshot');
  return { ...ctx, trips, container, store, snapshot };
}

describe('TemplatePicker uniform container cards', () => {
  it('omits Trip-only .xlsx controls while rendering kind cards and moving Enter focus from title', async () => {
    const { workspace } = await makeWorkspace();
    render(TemplatePicker, {
      props: {
        open: true,
        workspace,
        alone: false,
        workspaceName: 'Acme',
        onCreate: vi.fn(),
        onFromTemplate: vi.fn(),
        onEditTemplate: vi.fn(),
      },
    });

    expect(screen.queryByTestId('new-trip-template-xlsx')).toBeNull();
    expect(screen.queryByTestId('new-trip-xlsx')).toBeNull();
    expect(screen.queryByTestId('new-trip-xlsx-input')).toBeNull();
    expect(screen.getByTestId('empty-board')).toBeInTheDocument();
    expect(screen.getByTestId('new-wiki')).toBeInTheDocument();
    expect(screen.getByTestId('new-course')).toBeInTheDocument();
    expect(screen.getByTestId('new-trip')).toBeInTheDocument();

    const titleInput = screen.getByTestId('new-title');
    titleInput.focus();
    await fireEvent.keyDown(titleInput, { key: 'Enter' });
    expect(document.activeElement).toBe(screen.getByTestId('empty-board'));
  });
});

describe('TripHead workbook menu and quick-start bar', () => {
  it('labels the header menu "Files & workbook" and groups export and workbook actions', async () => {
    const { store, snapshot } = await makeEmptyTrip('Kyoto');
    render(TripHead, {
      props: {
        trip: snapshot,
        edit: store,
        own: false,
        totalKm: 0,
        tab: 'notes',
        onTab: vi.fn(),
        onReplace: vi.fn(),
      },
    });

    const menuButton = screen.getByTestId('trip-export');
    expect(menuButton).toHaveTextContent('Files & workbook');
    await openDropdown(menuButton);

    const items = [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].map((el) => ({
      action: el.dataset.action,
      text: el.textContent.trim(),
    }));
    expect(items).toEqual([
      { action: 'xlsx', text: 'Save as .xlsx' },
      { action: 'gpx', text: 'Save as .gpx' },
      { action: 'geojson', text: 'Save as .geojson' },
      { action: 'ics', text: 'Save as .ics' },
      { action: 'template', text: 'Blank workbook to fill in (.xlsx)' },
      { action: 'replace', text: 'Write a workbook over this trip…' },
    ]);
    // Exactly one separator divides export formats from workbook template & replace.
    expect(document.querySelectorAll('[role="separator"]')).toHaveLength(1);
    store.close();
  });

  it('shows quick-start bar on empty editable trips and hides it when read-only, populated, notice, or problem', async () => {
    const { store, snapshot } = await makeEmptyTrip('');
    const onReplace = vi.fn();
    const view = render(TripHead, {
      props: {
        trip: snapshot,
        edit: store,
        own: false,
        totalKm: 0,
        hasLivePlaces: false,
        tab: 'notes',
        onTab: vi.fn(),
        onReplace,
      },
    });

    expect(screen.getByTestId('trip-workbook-bar')).toBeInTheDocument();
    expect(screen.getByTestId('trip-template-xlsx')).toBeInTheDocument();
    expect(screen.getByTestId('trip-import-xlsx')).toBeInTheDocument();

    // Hidden when read-only (no onReplace or canEdit = false).
    await view.rerender({ onReplace: undefined });
    expect(screen.queryByTestId('trip-workbook-bar')).toBeNull();
    await view.rerender({ onReplace });
    expect(screen.getByTestId('trip-workbook-bar')).toBeInTheDocument();

    // Hidden when live places exist or trip has dates, budget, expenses, travelers, or >3 notes.
    await view.rerender({ hasLivePlaces: true });
    expect(screen.queryByTestId('trip-workbook-bar')).toBeNull();
    const firstNote = snapshot.notes[0];
    if (!firstNote) throw new Error('expected starter note');
    const populatedCases = [
      { ...snapshot, settings: { ...snapshot.settings, startDate: '2026-08-01' } },
      { ...snapshot, settings: { ...snapshot.settings, endDate: '2026-08-05' } },
      { ...snapshot, settings: { ...snapshot.settings, budgetHomeMinor: 100_000 } },
      {
        ...snapshot,
        travelers: [
          {
            id: 'trav-1',
            containerId: snapshot.container.id,
            name: 'Ari',
            role: '',
            sortOrder: 1,
            createdAt: 1,
            updatedAt: 1,
          },
        ],
      },
      {
        ...snapshot,
        expenses: [
          {
            id: 'exp-1',
            containerId: snapshot.container.id,
            title: 'Lunch',
            category: 'food' as const,
            amountMinor: 12_000,
            currency: 'KRW',
            expenseDate: '2026-08-01',
            splitMode: 'all_active_on_date' as const,
            notes: '',
            fileIds: [],
            splits: [],
            createdAt: 1,
            updatedAt: 1,
          },
        ],
      },
      { ...snapshot, notes: [...snapshot.notes, { ...firstNote, id: 'extra-note-4' }] },
    ];
    for (const populated of populatedCases) {
      await view.rerender({ hasLivePlaces: false, trip: populated });
      expect(screen.queryByTestId('trip-workbook-bar')).toBeNull();
    }
    await view.rerender({ hasLivePlaces: false, trip: snapshot });
    expect(screen.getByTestId('trip-workbook-bar')).toBeInTheDocument();

    // Hidden while notice or problem is shown.
    const notice = createRawSnippet(() => ({ render: () => '<span>Imported</span>' }));
    await view.rerender({ notice });
    expect(screen.queryByTestId('trip-workbook-bar')).toBeNull();
    await view.rerender({ notice: undefined });
    expect(screen.getByTestId('trip-workbook-bar')).toBeInTheDocument();

    store.problem = new Error('boom');
    await tick();
    expect(screen.queryByTestId('trip-workbook-bar')).toBeNull();
    store.problem = undefined;
    await tick();
    expect(screen.getByTestId('trip-workbook-bar')).toBeInTheDocument();

    // Dismissing hides the bar and moves focus to the header menu button so focus never drops to body.
    const dismissButton = screen.getByTestId('trip-workbook-bar-dismiss');
    dismissButton.focus();
    await fireEvent.click(dismissButton);
    await tick();
    expect(screen.queryByTestId('trip-workbook-bar')).toBeNull();
    const exportButton = screen.getByTestId('trip-export');
    expect(exportButton).toBeInTheDocument();
    expect(document.activeElement).toBe(exportButton);

    // Switching to another empty trip shows the bar again.
    await view.rerender({
      trip: { ...snapshot, container: { ...snapshot.container, id: 'other-empty-trip' } },
    });
    expect(screen.getByTestId('trip-workbook-bar')).toBeInTheDocument();
    store.close();
  });

  it('keeps focus with aria-disabled/aria-busy during template download, blocks duplicates, and reports errors', async () => {
    const { world, trips, store, snapshot } = await makeEmptyTrip('');
    const saveBlobSpy = vi.spyOn(saveModule, 'saveBlob').mockImplementation(() => undefined);
    const realTemplateXlsx = trips.templateXlsx.bind(trips);
    let releaseTemplate!: () => void;
    const gate = new Promise<void>((resolve) => {
      releaseTemplate = resolve;
    });
    const templateSpy = vi.spyOn(trips, 'templateXlsx').mockImplementation(async (workspaceId) => {
      const result = await realTemplateXlsx(workspaceId);
      await gate;
      return result;
    });
    vi.spyOn(store, 'api').mockResolvedValue(trips);

    render(TripHead, {
      props: {
        trip: snapshot,
        edit: store,
        own: false,
        totalKm: 0,
        tab: 'notes',
        onTab: vi.fn(),
        onReplace: vi.fn(),
      },
    });

    const downloadButton = screen.getByTestId('trip-template-xlsx');
    downloadButton.focus();
    expect(document.activeElement).toBe(downloadButton);
    await fireEvent.click(downloadButton);
    await vi.waitFor(() => {
      expect(templateSpy).toHaveBeenCalledTimes(1);
    });
    expect(downloadButton).not.toBeDisabled();
    expect(downloadButton).toHaveAttribute('aria-disabled', 'true');
    expect(downloadButton).toHaveAttribute('aria-busy', 'true');
    expect(document.activeElement).toBe(downloadButton);

    await fireEvent.click(downloadButton);
    expect(templateSpy).toHaveBeenCalledTimes(1);

    releaseTemplate();
    await vi.waitFor(() => {
      expect(templateSpy).toHaveBeenCalledWith(world.workspace.id);
      expect(saveBlobSpy).toHaveBeenCalledWith(expect.any(Blob), 'trip-template.xlsx');
      expect(downloadButton).toHaveAttribute('aria-busy', 'false');
    });
    expect(downloadButton).toHaveAttribute('aria-disabled', 'false');
    expect(document.activeElement).toBe(downloadButton);

    // Failure reports to `edit.problem` and clears busy state.
    const boom = new Error('network down');
    templateSpy.mockRejectedValueOnce(boom);
    await fireEvent.click(downloadButton);
    await vi.waitFor(() => {
      expect(store.problem).toBe(boom);
    });
    expect(screen.getByTestId('trip-problem')).toBeInTheDocument();
    store.close();
  });
});

describe('MemoryTrips workbook title fallback and preview archive', () => {
  it('adopts renamed .xlsx stems on untitled trips in replaceXlsx and preserves template/named trips', async () => {
    const { world, backend } = await makeWorkspace();
    const trips = await backend.trips();
    const xlsxType = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet';

    for (const filename of [
      'trip-template.xlsx',
      'trip-template (1).xlsx',
      'TRIP-TEMPLATE(2).XLSX',
    ]) {
      const untitled = await trips.createTrip(world.workspace.id, {
        title: '',
        visibility: 'open',
      });
      const replaced = await trips.replaceXlsx(
        world.workspace.id,
        untitled.id,
        new File(['PK'], filename, { type: xlsxType }),
      );
      expect(replaced.container.title, `replace ${filename}`).toBe('');
      const imported = await trips.importXlsx(
        world.workspace.id,
        new File(['PK'], filename, { type: xlsxType }),
        '',
      );
      expect(imported.container.title, `import ${filename}`).toBe('');
    }

    const untitled = await trips.createTrip(world.workspace.id, { title: '', visibility: 'open' });
    const adopted = await trips.replaceXlsx(
      world.workspace.id,
      untitled.id,
      new File(['PK'], 'kyoto-autumn.xlsx', { type: xlsxType }),
    );
    expect(adopted.container.title).toBe('kyoto-autumn');
    expect((await trips.snapshot(world.workspace.id, untitled.id)).container.title).toBe(
      'kyoto-autumn',
    );

    const named = await trips.createTrip(world.workspace.id, {
      title: 'Named Trip',
      visibility: 'open',
    });
    const kept = await trips.replaceXlsx(
      world.workspace.id,
      named.id,
      new File(['PK'], 'other-name.xlsx', { type: xlsxType }),
    );
    expect(kept.container.title).toBe('Named Trip');

    const overlong = await trips.createTrip(world.workspace.id, { title: '', visibility: 'open' });
    const rejected = await trips.replaceXlsx(
      world.workspace.id,
      overlong.id,
      new File(['PK'], `${'a'.repeat(201)}.xlsx`, { type: xlsxType }),
    );
    expect(rejected.container.title).toBe('');

    const renamed = new File(['PK'], 'jeju-family.xlsx', { type: xlsxType });
    expect((await trips.importXlsx(world.workspace.id, renamed, '')).container.title).toBe(
      'jeju-family',
    );
    const explicit = new File(['PK'], 'trip-template.xlsx', { type: xlsxType });
    expect(
      (await trips.importXlsx(world.workspace.id, explicit, '  Kyoto  ')).container.title,
    ).toBe('Kyoto');
  });

  it('returns a non-empty valid ZIP .xlsx archive from templateXlsx and exportFile in preview mode', async () => {
    const { world, backend } = await makeWorkspace();
    const trips = await backend.trips();
    const { bytes, name } = await trips.templateXlsx(world.workspace.id);
    expect(name).toBe('trip-template.xlsx');
    expect(bytes.size).toBeGreaterThan(0);

    const raw = new Uint8Array(await bytes.arrayBuffer());
    expect(raw.slice(0, 4)).toEqual(new Uint8Array([0x50, 0x4b, 0x03, 0x04]));
    expect(examine(raw)).toEqual({ kind: 'format', format: 'xlsx' });

    const entries = zipEntries(raw);
    expect(entries?.map((entry) => entry.name)).toEqual([
      '[Content_Types].xml',
      '_rels/.rels',
      'xl/workbook.xml',
      'xl/_rels/workbook.xml.rels',
      'xl/styles.xml',
      'xl/worksheets/sheet1.xml',
      'xl/worksheets/sheet2.xml',
      'xl/worksheets/sheet3.xml',
    ]);

    const view = new DataView(raw.buffer, raw.byteOffset, raw.byteLength);
    for (const entry of entries ?? []) {
      const data = storedPart(raw, entry, 64 * 1024);
      expect(data, entry.name).toBeDefined();
      expect(crc32(data ?? new Uint8Array()), `crc32 ${entry.name}`).toBe(entry.crc);
      expect(view.getUint16(entry.offset + 12, true), `dos date ${entry.name}`).toBe(0x0021);
    }

    const book = await readWorkbook(raw.buffer);
    expect(book.sheets.map((sheet) => sheet.name)).toEqual([
      '00_안내',
      '1_일정_노트',
      '2_경비_정산',
    ]);
    expect(book.fonts[0]?.family).toBe('맑은 고딕');
    expect(book.styles).toHaveLength(4);
    expect(book.styles[3]?.wrap).toBe(true);
    expect(book.sheets[0]?.merges).toEqual(new Uint32Array([0, 0, 0, 1]));

    const decode = (part: string): string => {
      const entry = entries?.find((item) => item.name === part);
      const data = entry ? storedPart(raw, entry, 64 * 1024) : undefined;
      return data ? new TextDecoder().decode(data) : '';
    };
    expect(decode('xl/workbook.xml')).toContain('<workbookPr/>');
    expect(decode('xl/styles.xml')).toContain('wrapText="1"');
    expect(decode('xl/worksheets/sheet1.xml')).toContain('FVOCI 여행 양식 · FVOCI trip workbook');
    expect(decode('xl/worksheets/sheet1.xml')).toContain('width="28"');

    const created = await trips.createTrip(world.workspace.id, {
      title: 'Kyoto',
      visibility: 'open',
    });
    const exported = await trips.exportFile(world.workspace.id, created.id, 'xlsx');
    expect(exported.name).toBe('Kyoto.xlsx');
    expect(exported.bytes.size).toBeGreaterThan(0);
    const exportRaw = new Uint8Array(await exported.bytes.arrayBuffer());
    expect(examine(exportRaw)).toEqual({ kind: 'format', format: 'xlsx' });
    const exportBook = await readWorkbook(exportRaw.buffer);
    expect(exportBook.sheets.map((sheet) => sheet.name)).toEqual([
      '00_안내',
      '1_일정_노트',
      '2_경비_정산',
    ]);
  });
});
