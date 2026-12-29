/**
 * The studio's panel and the migration wizard as the reader uses them: headings found by what is
 * typed, a goal for the length kept by document, the text saved as a file; the authors not
 * matched alone, what to check after an import, and the report of it.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { budgetKey, readBudget } from '$lib/features/document-studio/studio-budget.ts';
import { StudioDocument } from '$lib/features/document-studio/studio-document.svelte.ts';
import { StudioGoal } from '$lib/features/document-studio/studio-goal.svelte.ts';
import StudioInspectorDrawer from '$lib/features/document-studio/StudioInspectorDrawer.svelte';
import MigrationPreviewStep from '$lib/features/migration-hub/MigrationPreviewStep.svelte';
import SoftLandingLaunchpad from '$lib/features/migration-hub/SoftLandingLaunchpad.svelte';
import type { CommitMigrationResponse } from '$lib/state/migration-types.ts';

import { setup } from '../state/support.ts';

const saved: { blob: Blob; name: string }[] = [];
const goalsKept = (): string[] =>
  Object.keys(localStorage).filter((key) => key.startsWith('fvoci:studio-'));
const names = (): (string | null)[] =>
  screen.queryAllByTestId('studio-outline-item').map((item) => item.textContent.trim());

beforeEach(() => {
  localStorage.clear();
  saved.length = 0;
  vi.spyOn(URL, 'createObjectURL').mockImplementation((blob) => {
    saved.push({ blob: blob as Blob, name: '' });
    return 'blob:saved';
  });
  vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
    this: HTMLAnchorElement,
  ) {
    const last = saved.at(-1);
    if (last) last.name = this.download;
  });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

async function opened(files: Record<string, string>): Promise<StudioDocument[]> {
  const { workspace, backend } = setup();
  await workspace.load();
  const board = workspace.containers.find((container) => container.kind === 'board');
  if (!board) throw new Error('the seed has no board');
  return Promise.all(
    Object.entries(files).map(async ([name, text]) => {
      const { fileId } = await backend.upload(board.id, new File([text], name));
      const doc = new StudioDocument(workspace, { containerId: board.id, fileId }, true);
      await doc.open();
      return doc;
    }),
  );
}

function drawer(doc: StudioDocument | undefined) {
  if (!doc) throw new Error('no document');
  const onJump = vi.fn();
  const props = {
    tab: 'outline' as const,
    containerTitle: undefined,
    containerHref: undefined,
    onContainer: vi.fn(),
    onTab: vi.fn(),
    onJump,
    onClose: vi.fn(),
  };
  const { rerender } = render(StudioInspectorDrawer, { doc, ...props });
  return { onJump, show: (next: StudioDocument | undefined) => rerender({ doc: next, ...props }) };
}

async function setGoal(target: string): Promise<void> {
  await fireEvent.click(screen.getByTestId('studio-goal-edit'));
  await fireEvent.input(screen.getByTestId('studio-goal-target'), { target: { value: target } });
  await fireEvent.click(screen.getByTestId('studio-goal-save'));
}

describe("the studio's panel", () => {
  it('finds headings by what is typed: Enter goes to the first, Escape empties the field first', async () => {
    const [doc] = await opened({ 'a.md': '# One\n\ntext\n\n## Two\n\n# Twofold\n' });
    const { onJump } = drawer(doc);
    const field = screen.getByTestId('studio-outline-filter');
    await fireEvent.keyDown(field, { key: 'Enter' });
    expect(onJump).not.toHaveBeenCalled();

    await fireEvent.input(field, { target: { value: 'two' } });
    expect(names()).toEqual(['Two', 'Twofold']);
    await fireEvent.keyDown(field, { key: 'Enter', isComposing: true });
    expect(onJump).not.toHaveBeenCalled();
    await fireEvent.keyDown(field, { key: 'Enter' });
    expect(onJump).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ text: 'Two' }));

    // The studio closes its panel on an Escape nobody took.
    expect(await fireEvent.keyDown(field, { key: 'Escape' })).toBe(false);
    expect(names()).toHaveLength(3);
    expect(await fireEvent.keyDown(field, { key: 'Escape' })).toBe(true);
  });

  it('keeps a goal by document, what is typed for one never shown at another', async () => {
    const [one, other] = await opened({ 'a.md': '# One\n12345', 'b.md': '# Two' });
    const { show } = drawer(one);
    await setGoal('none');
    expect(screen.getByRole('alert')).toHaveTextContent('from 1 to 10,000,000');
    expect(goalsKept()).toEqual([]);
    await fireEvent.input(screen.getByTestId('studio-goal-target'), { target: { value: '20' } });
    await fireEvent.click(screen.getByTestId('studio-goal-save'));
    expect(screen.getByTestId('studio-goal-progress')).toHaveTextContent('10 of 20 (50%)');
    expect(screen.getByTestId('studio-goal-standing')).toHaveTextContent('Characters to go: 10');
    expect(screen.queryByTestId('studio-goal-unkept')).toBeNull();
    await waitFor(() => {
      expect(screen.getByTestId('studio-goal-edit')).toHaveFocus();
    });

    one?.setText('# One\n123456789012345678');
    await waitFor(() => {
      expect(screen.getByTestId('studio-goal-standing')).toHaveTextContent('over the goal: 3');
    });

    await fireEvent.input(screen.getByTestId('studio-outline-filter'), { target: { value: 'x' } });
    await show(other);
    expect(names()).toEqual(['Two']);
    expect(screen.queryByTestId('studio-goal-progress')).toBeNull();
    await show(one);
    expect(screen.getByTestId('studio-goal-progress')).toHaveTextContent('23 of 20 (115%)');
    await fireEvent.click(screen.getByTestId('studio-goal-clear'));
    expect(goalsKept()).toEqual([]);
  });

  it('saves what is edited as a file of its own kind', async () => {
    const [doc] = await opened({ 'My notes.md': '# One' });
    drawer(doc);
    doc?.setText('# One\n\nmore');
    await fireEvent.click(screen.getByTestId('studio-save-md'));
    expect(screen.queryByTestId('studio-save-txt')).toBeNull();
    expect([saved[0]?.name, await saved[0]?.blob.text()]).toEqual(['My notes.md', '# One\n\nmore']);
  });
});

describe('the goal of a document', () => {
  const place = { userId: 'u1', containerId: 'c1', fileId: 'f1' };

  it('is kept by reader and file, followed from another tab, and forgotten once cleared', () => {
    const goal = new StudioGoal(place);
    expect(localStorage).toHaveLength(0);
    goal.set({ unit: 'words', target: 700 });
    expect([goal.kept, new StudioGoal(place).budget]).toEqual([true, goal.budget]);
    expect(new StudioGoal({ ...place, userId: 'u2' }).budget).toBeUndefined();

    localStorage.setItem(budgetKey(place), '{"unit":"chars","target":900}');
    goal.follow('another key');
    expect(goal.budget?.target).toBe(700);
    goal.follow(budgetKey(place));
    expect(goal.budget).toEqual({ unit: 'chars', target: 900 });

    goal.set(undefined);
    expect(localStorage).toHaveLength(0);
  });

  it.each(['no JSON', 'null', '{"unit":"pages","target":3}', '{"unit":"words","target":"3"}'])(
    'is none where what is kept is not one: %s',
    (text) => {
      localStorage.setItem(budgetKey(place), text);
      expect(readBudget(place)).toBeUndefined();
    },
  );

  it.each([
    ['nothing is kept of the document', undefined],
    ['the browser refuses to keep it', place],
  ])('lasts as long as the document where %s, and says so', (_, where) => {
    for (const method of ['getItem', 'setItem'] as const) {
      vi.spyOn(Storage.prototype, method).mockImplementation(() => {
        throw new Error('refused');
      });
    }
    const goal = new StudioGoal(where);
    goal.set({ unit: 'chars', target: 10 });
    expect([goal.budget?.target, goal.kept, localStorage.length]).toEqual([10, false, 0]);
  });
});

describe('the migration wizard', () => {
  const members = ['m1', 'm2'].map((id) => ({ id, username: id, displayName: `Member ${id}` }));
  const authors = Array.from({ length: 25 }, (_, at) => ({
    externalKey: `a${at}`,
    displayName: `Author ${at}`,
    email: null,
    suggestedMemberId: null,
  }));
  const rows = (): HTMLElement[] => screen.queryAllByTestId('migration-author-row');

  function preview() {
    const props = {
      prepared: {
        uploadId: 'u',
        fileName: 'export.json',
        fileBytes: 1,
        inspection: {
          detectedFormat: 'trello' as const,
          sourceProduct: 'Trello',
          conceptBridgeKey: 'trello_jira_linear' as const,
          targetModules: ['board' as const],
          estimatedItems: 3,
          attachmentCount: 0,
          detectedAuthors: authors,
          availableMembers: members,
          warnings: [{ code: 'missing_local_asset' as const, item: 'a.png', reason: 'missing' }],
        },
      },
      ownSpace: false,
      members,
      skipDuplicates: false,
      keepScheduling: false,
      committing: false,
      onAuthorChange: vi.fn(),
      onSkipDuplicatesChange: vi.fn(),
      onKeepSchedulingChange: vi.fn(),
      onChangeFile: vi.fn(),
      onCommit: vi.fn(),
    };
    // Every author but the last three is matched.
    const authorMap = Object.fromEntries(
      authors.slice(0, 22).map((one) => [one.externalKey, 'm1']),
    );
    const { rerender } = render(MigrationPreviewStep, { ...props, authorMap });
    return { match: (key: string) => rerender({ authorMap: { ...authorMap, [key]: 'm2' } }) };
  }

  it('shows the authors not matched alone, and keeps a row there once it is matched', async () => {
    const { match } = preview();
    const status = screen.getByTestId('migration-scorecard');
    expect(status).toHaveAttribute('data-status', 'unmapped_authors');
    expect(screen.getByTestId('migration-score-coverage')).toHaveTextContent('22 of 25 (88%)');
    expect(status).toHaveTextContent('Broken links and missing files: 1');
    expect(rows()).toHaveLength(20);

    const toggle = screen.getByTestId('migration-unmapped-only');
    await fireEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-pressed', 'true');
    expect(rows().map((row) => row.querySelector('label')?.textContent.trim())).toEqual([
      'Author 22',
      'Author 23',
      'Author 24',
    ]);
    expect(screen.queryByTestId('migration-authors-more')).toBeNull();

    await match('a23');
    expect(toggle).toHaveTextContent('Show unmapped only (2)');
    expect(rows()).toHaveLength(3);
    await fireEvent.click(toggle);
    expect(rows()).toHaveLength(20);
  });

  it('lists what to check after an import, and saves the report as it is ticked', async () => {
    const result: CommitMigrationResponse = {
      detectedFormat: 'trello',
      sourceProduct: 'Trello',
      conceptBridgeKey: 'trello_jira_linear',
      createdContainers: [{ id: 'b1', kind: 'board', title: 'Plan', path: '/w/w1/boards/b1' }],
      summary: {
        format: 'trello',
        imported: { boards: 1, wikis: 0, cards: 2, pages: 0, comments: 0, files: 0 },
        membersLeftOut: 0,
        containerIds: ['b1'],
        skipped: [],
        warnings: [],
        warningsOmitted: 2,
      },
    };
    render(SoftLandingLaunchpad, {
      workspaceId: 'w1',
      workspaceName: 'Team: A',
      result,
      containerHref: ({ id }) => `/app/w/w1/boards/${id}`,
      onOpenContainer: vi.fn(),
      onImportAnother: vi.fn(),
    });
    const list = screen.getByTestId('launchpad-checklist');
    expect(list).toHaveTextContent('compare it with the source (1)');
    expect(list).toHaveTextContent('skipped or changed (2)');
    await fireEvent.click(screen.getByTestId('launchpad-check-spaces'));
    await fireEvent.click(screen.getByTestId('launchpad-report-md'));
    await fireEvent.click(screen.getByTestId('launchpad-report-csv'));
    expect(saved.map(({ name }) => name)).toEqual([
      'FVOCI post-migration verification report Team_ A.md',
      'FVOCI post-migration verification report Team_ A.csv',
    ]);
    const report = await saved[0]?.blob.text();
    expect(report).toContain('- [x] Open each new space');
    expect(report).toContain('- [ ] Read the notices');
    expect(report).toContain(`| Plan | Board | ${location.origin}/app/w/w1/boards/b1 |`);
  });
});
