/**
 * The studio's panel and the migration wizard as the reader uses them: headings found by what is
 * typed, a goal for the length kept by document, the text saved as a file; and the authors of an
 * export not matched, alone. What follows an import is in `e2e/studio-migration-2.spec.ts`.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { budgetKey, readBudget } from '$lib/features/document-studio/studio-budget.ts';
import { StudioDocument } from '$lib/features/document-studio/studio-document.svelte.ts';
import { StudioGoal } from '$lib/features/document-studio/studio-goal.svelte.ts';
import { statsOf } from '$lib/features/document-studio/studio-outline.ts';
import StudioInspectorDrawer from '$lib/features/document-studio/StudioInspectorDrawer.svelte';
import MigrationPreviewStep from '$lib/features/migration-hub/MigrationPreviewStep.svelte';
import MigrationVerification from '$lib/features/migration-hub/MigrationVerification.svelte';

import { setup } from '../state/support.ts';

vi.mock('$lib/features/document-studio/studio-outline.ts', { spy: true });

const saved: { blob: Blob; name: string }[] = [];
const goalsKept = (): string[] =>
  Object.keys(localStorage).filter((key) => key.startsWith('fvoci:studio-budget:'));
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
  it('says how long the document is with its thousands parted', async () => {
    const [doc] = await opened({ 'a.md': 'word\n\n'.repeat(1234) });
    drawer(doc);
    const said = ['characters', 'words', 'paragraphs'].map(
      (figure) => screen.getByTestId(`studio-stats-${figure}`).textContent,
    );
    expect(said).toEqual(['4,936', '1,234', '1,234']);
  });

  it('counts again only where the text is another', async () => {
    const [one, other] = await opened({ 'a.md': 'one two', 'b.md': 'one two' });
    const { show } = drawer(one);
    const counted = vi.mocked(statsOf).mock.calls.length;
    await show(other);
    expect(statsOf).toHaveBeenCalledTimes(counted);
    other?.setText('one two three');
    await waitFor(() => {
      expect(screen.getByTestId('studio-stats-words')).toHaveTextContent('3');
    });
    expect(statsOf).toHaveBeenCalledTimes(counted + 1);
  });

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

  it('is read again as the panel opens, and gone once another tab emptied it all', async () => {
    const [doc] = await opened({ 'a.md': '# One' });
    doc?.goal.set({ unit: 'chars', target: 100 });
    localStorage.setItem(goalsKept()[0] ?? '', '{"unit":"chars","target":900}');
    drawer(doc);
    await waitFor(() => {
      expect(screen.getByTestId('studio-goal-progress')).toHaveTextContent('of 900');
    });
    localStorage.clear();
    await fireEvent(window, new StorageEvent('storage', { key: null }));
    expect(screen.queryByTestId('studio-goal-progress')).toBeNull();
  });

  it('stays, and says so, where the browser will not forget it', async () => {
    const [doc] = await opened({ 'a.md': '# One' });
    drawer(doc);
    await setGoal('20');
    const refusing = vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(() => {
      throw new Error('denied');
    });
    await fireEvent.click(screen.getByTestId('studio-goal-clear'));
    expect(screen.getByRole('alert')).toHaveTextContent('not saved');
    refusing.mockRestore();
    await fireEvent.click(screen.getByTestId('studio-goal-clear'));
    expect([doc?.goal.budget, goalsKept()]).toEqual([undefined, []]);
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
    goal.follow(null);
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
    return {
      match: (...keys: string[]) =>
        rerender({
          authorMap: { ...authorMap, ...Object.fromEntries(keys.map((key) => [key, 'm2'])) },
        }),
    };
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

    // With the last of them matched the button goes: the focus it had is not lost with it.
    await fireEvent.click(toggle);
    await match('a22', 'a23', 'a24');
    await fireEvent.click(toggle);
    expect(toggle).not.toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByRole('heading', { name: /Match external authors/ })).toHaveFocus();
    });
  });

  it('asks after an import to check only what there is to check', () => {
    const imported = { boards: 0, wikis: 0, cards: 0, pages: 0, comments: 0, files: 0 };
    const none = { membersLeftOut: 0, containerIds: [], skipped: [], warnings: [] };
    const made = { id: 'b1', kind: 'board' as const, title: 'Plan', path: '/w/w1/boards/b1' };
    const checks = (containers: (typeof made)[], ownSpace: boolean, warningsOmitted = 0) => {
      cleanup();
      render(MigrationVerification, {
        result: {
          detectedFormat: 'fvoci',
          sourceProduct: 'FVOCI',
          conceptBridgeKey: 'fvoci',
          createdContainers: containers,
          summary: { ...none, format: 'fvoci', imported, warningsOmitted },
        },
        inspection: { targetModules: ['board'], detectedAuthors: authors },
        ownSpace,
        workspaceId: 'w1',
        workspaceName: 'Team',
        containerHref: () => '/',
      });
      return screen.queryAllByRole('checkbox').map((box) => box.dataset.testid?.slice(16));
    };
    expect(checks([made], false, 2)).toEqual(['spaces', 'notices', 'authors']);
    expect(checks([made], true)).toEqual(['spaces']);
    expect(checks([], false)).toEqual([]);
  });
});
