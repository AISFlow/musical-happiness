/**
 * Blank Trip `.xlsx` template download in `TemplatePicker` and unrenamed template
 * filename handling in `MemoryTrips.importXlsx`.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import TemplatePicker from '$lib/features/shell/TemplatePicker.svelte';
import { storedPart, zipEntries } from '$lib/file-viewer/zip-directory.ts';
import * as saveModule from '$lib/save.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import { providePeople } from '$lib/state/people.ts';
import type { People, WorkspaceMember } from '$lib/state/people-types.ts';
import type { Teams } from '$lib/state/team-types.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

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

describe('TemplatePicker blank trip .xlsx download', () => {
  it('renders download alongside upload, downloads without closing the picker, and hides both when initial members are picked', async () => {
    const { world, backend, workspace, otherId } = await makeWorkspace();
    const saveBlobSpy = vi.spyOn(saveModule, 'saveBlob').mockImplementation(() => undefined);
    const tripsApi = await backend.trips();
    const realTemplateXlsx = tripsApi.templateXlsx.bind(tripsApi);
    let releaseTemplate!: () => void;
    const gate = new Promise<void>((resolve) => {
      releaseTemplate = resolve;
    });
    const templateSpy = vi
      .spyOn(tripsApi, 'templateXlsx')
      .mockImplementation(async (workspaceId) => {
        const result = await realTemplateXlsx(workspaceId);
        await gate;
        return result;
      });
    vi.spyOn(backend, 'trips').mockResolvedValue(tripsApi);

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

    const downloadButton = screen.getByTestId('new-trip-template-xlsx');
    const uploadButton = screen.getByTestId('new-trip-xlsx');
    expect(downloadButton).toBeInTheDocument();
    expect(uploadButton).toBeInTheDocument();

    // Enter in title input still moves focus to the first kind card button.
    const titleInput = screen.getByTestId('new-title');
    titleInput.focus();
    await fireEvent.keyDown(titleInput, { key: 'Enter' });
    expect(document.activeElement).toBe(screen.getByTestId('empty-board'));

    // Clicking download preserves keyboard focus with aria-disabled/aria-busy while in flight,
    // blocks duplicate downloads, calls templateXlsx + saveBlob, and keeps the dialog open.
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
    expect(screen.getByTestId('template-picker')).toBeInTheDocument();
    expect(downloadButton).not.toBeDisabled();
    expect(downloadButton).toHaveAttribute('aria-disabled', 'false');
    expect(document.activeElement).toBe(downloadButton);

    // Picking an initial private collaborator hides both workbook buttons.
    await fireEvent.click(screen.getByTestId('new-visibility-private'));
    const picker = await screen.findByTestId('new-private-members');
    const addOther = picker.querySelector<HTMLButtonElement>(
      `[data-testid="new-private-member-add"][data-user-id="${otherId}"]`,
    );
    if (!addOther) throw new Error('expected teammate add button');
    await fireEvent.click(addOther);
    expect(screen.queryByTestId('new-trip-template-xlsx')).toBeNull();
    expect(screen.queryByTestId('new-trip-xlsx')).toBeNull();
  });

  it('reports template download errors via workspace.report without closing the picker', async () => {
    const { backend, workspace } = await makeWorkspace();
    const boom = new Error('network down');
    const tripsApi = await backend.trips();
    vi.spyOn(tripsApi, 'templateXlsx').mockRejectedValue(boom);
    vi.spyOn(backend, 'trips').mockResolvedValue(tripsApi);
    const reportSpy = vi.spyOn(workspace, 'report');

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

    const downloadButton = screen.getByTestId('new-trip-template-xlsx');
    await fireEvent.click(downloadButton);
    await vi.waitFor(() => {
      expect(reportSpy).toHaveBeenCalledWith('load', boom);
      expect(downloadButton).toHaveAttribute('aria-busy', 'false');
    });
    expect(screen.getByTestId('template-picker')).toBeInTheDocument();
    expect(downloadButton).not.toBeDisabled();
    expect(downloadButton).toHaveAttribute('aria-disabled', 'false');
  });
});

describe('MemoryTrips.importXlsx filename title fallback', () => {
  it('leaves unrenamed template downloads untitled while preserving renamed stems and explicit titles', async () => {
    const { world, backend } = await makeWorkspace();
    const trips = await backend.trips();
    const xlsxType = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet';

    for (const filename of [
      'trip-template.xlsx',
      'trip-template (1).xlsx',
      'TRIP-TEMPLATE(2).XLSX',
    ]) {
      const file = new File(['PK'], filename, { type: xlsxType });
      const result = await trips.importXlsx(world.workspace.id, file, '');
      expect(result.container.title, filename).toBe('');
    }

    const renamed = new File(['PK'], 'jeju-family.xlsx', { type: xlsxType });
    expect((await trips.importXlsx(world.workspace.id, renamed, '')).container.title).toBe(
      'jeju-family',
    );

    const explicit = new File(['PK'], 'trip-template.xlsx', { type: xlsxType });
    expect(
      (await trips.importXlsx(world.workspace.id, explicit, '  Kyoto  ')).container.title,
    ).toBe('Kyoto');
  });

  it('returns a non-empty valid ZIP .xlsx archive from templateXlsx in preview mode', async () => {
    const { world, backend } = await makeWorkspace();
    const trips = await backend.trips();
    const { bytes, name } = await trips.templateXlsx(world.workspace.id);
    expect(name).toBe('trip-template.xlsx');
    expect(bytes.size).toBeGreaterThan(0);

    const raw = new Uint8Array(await bytes.arrayBuffer());
    expect(raw.slice(0, 4)).toEqual(new Uint8Array([0x50, 0x4b, 0x03, 0x04]));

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

    const decode = (part: string): string => {
      const entry = entries?.find((item) => item.name === part);
      const data = entry ? storedPart(raw, entry, 64 * 1024) : undefined;
      return data ? new TextDecoder().decode(data) : '';
    };
    const workbookXml = decode('xl/workbook.xml');
    expect(workbookXml).toContain('<workbookPr/>');
    expect(workbookXml).toContain('00_안내');
    expect(workbookXml).toContain('1_일정_노트');
    expect(workbookXml).toContain('2_경비_정산');
    expect(decode('xl/styles.xml')).toContain('wrapText="1"');
    expect(decode('xl/worksheets/sheet1.xml')).toContain('FVOCI 여행 양식 · FVOCI trip workbook');
  });
});
