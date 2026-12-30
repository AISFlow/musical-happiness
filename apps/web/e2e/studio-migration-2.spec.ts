/**
 * The studio's panel and the migration wizard, end to end on the in-memory backend: a heading
 * found and gone to, in a text file as it is edited and as it reads; a goal for the length kept on
 * this browser (and nothing of a diary); the text saved as a file; an export's authors matched,
 * and the report of its import. The phone is one of 390 × 844.
 */
import { readFile } from 'node:fs/promises';

import { expect, test, type Page } from '@playwright/test';

import { wordDocument } from '../tests/support/studio-files.ts';

import { WORKSPACE } from './address.ts';
import {
  boot,
  changedInDiary,
  fields,
  openStudio,
  panel,
  studioKeys,
  studioPath,
  upload,
} from './document-studio.support.ts';
import { goInside } from './wiki.support.ts';

test.beforeEach(async ({ page }, { project }) => {
  if (project.name === 'mobile') await page.setViewportSize({ width: 390, height: 844 });
});

/** Presses `button`, and reads the file the browser saves: its name, and what it holds. */
async function savedBy(page: Page, button: string): Promise<{ name: string; text: string }> {
  const [download] = await Promise.all([
    page.waitForEvent('download'),
    page.getByTestId(button).click(),
  ]);
  const path = test.info().outputPath(`${button}.txt`);
  await download.saveAs(path);
  return { name: download.suggestedFilename(), text: await readFile(path, 'utf8') };
}

/** Nothing of the page is wider than its window. */
const overflow = (page: Page): Promise<number> =>
  page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);

async function setGoal(page: Page, target: string, unit: 'chars' | 'words'): Promise<void> {
  await page.getByTestId('studio-goal-edit').click();
  await expect(page.getByTestId('studio-goal-target')).toBeFocused();
  await page.getByTestId('studio-goal-target').fill(target);
  await page.getByTestId('studio-goal-unit').selectOption(unit);
  await page.getByTestId('studio-goal-target').press('Enter');
}

test('a heading is found and gone to, and the document is saved as text and as Markdown', async ({
  page,
}) => {
  const { workspaceId, boardId } = await boot(page);
  const fileId = await upload(page, boardId, 'Report.docx', wordDocument());
  await openStudio(page, studioPath(workspaceId, boardId, fileId));
  await panel(page, 'outline');
  const items = page.getByTestId('studio-outline-item');
  await expect(items).toHaveText(['Studio report', 'Second part']);
  await expect(page.getByTestId('studio-stats-pages')).toHaveText('about 1');
  expect(await overflow(page)).toBeLessThanOrEqual(0);

  const markdown = await savedBy(page, 'studio-save-md');
  expect(markdown.name).toBe('Report.md');
  expect(markdown.text).toContain('# Studio report\n\nHello world\n\n| A1 | B1 |');
  const text = await savedBy(page, 'studio-save-txt');
  expect(text.name).toBe('Report.txt');
  expect(text.text).toContain('Studio report\nHello world\n');

  const filter = page.getByTestId('studio-outline-filter');
  await filter.fill('nowhere');
  await expect(page.getByTestId('studio-outline-none')).toBeVisible();
  // Escape is the field's while something is typed: the panel, over the document on a phone, stays.
  await filter.press('Escape');
  await expect(items).toHaveCount(2);
  await filter.fill('SECOND');
  await expect(items).toHaveText(['Second part']);
  await filter.press('Enter');
  await expect(fields(page).and(page.locator(':focus'))).toHaveValue('Second part');
});

/** The line of a text file the focus or the caret is at; whether it shows with some under it. */
const placeOf = (page: Page) =>
  page.evaluate(() => {
    const at = document.activeElement ?? document.body;
    const lineAt = (text: string, offset: number) => text.slice(offset).split('\n', 1)[0]?.trim();
    let [line, top] = [at.textContent as string | undefined, at.getBoundingClientRect().top];
    const caret = document.getSelection();
    if (at instanceof HTMLTextAreaElement) {
      const { lineHeight, paddingTop } = getComputedStyle(at);
      const above = at.value.slice(0, at.selectionStart).split('\n').length - 1;
      line = lineAt(at.value, at.selectionStart);
      top += parseFloat(paddingTop) + above * parseFloat(lineHeight) - at.scrollTop;
    } else if (at.tagName === 'PRE' && caret?.anchorNode) {
      const mark = document.createRange();
      mark.setStart(caret.anchorNode, caret.anchorOffset);
      mark.setEnd(caret.anchorNode, caret.anchorOffset + 1);
      [line, top] = [lineAt(at.textContent, caret.anchorOffset), mark.getBoundingClientRect().top];
    }
    const pane = at.closest('textarea, [data-testid="studio-text-preview"]');
    const box = pane?.getBoundingClientRect() ?? new DOMRect();
    // The room over a line's letters may be cut (Safari); a quarter of the pane is under it.
    const foot = Math.min(innerHeight, box.bottom);
    return { line, seen: top > box.top - 5 && top < foot - (foot - box.top) / 4 };
  });

for (const [mode, name] of [
  ['read', 'long.md'],
  ['read', 'long.txt'],
  ['edit', 'long.md'],
] as const) {
  test(`a heading of ${name} is gone to in the "${mode}" view`, async ({ page }) => {
    const { workspaceId, boardId } = await boot(page);
    // One heading is inside a toggle, and the lines end as Windows ends them.
    const filler = 'A line of it.\n\n'.repeat(80);
    const toggle = '<details><summary>More</summary>\n\n# Folded\n\n</details>\n\n';
    const text = `# First\n\n${filler}${toggle}# Third\n\n${filler}## The *last*\n\n${filler}`;
    const fileId = await upload(page, boardId, name, text.replaceAll('\n', '\r\n'));
    await openStudio(page, studioPath(workspaceId, boardId, fileId));
    await page.getByTestId(`studio-mode-${mode}`).click();
    const drawn = mode === 'read' && name.endsWith('.md');
    const arrived = (mark: string, line: string) =>
      expect.poll(() => placeOf(page)).toEqual({ line: drawn ? line : mark + line, seen: true });

    await panel(page, 'outline');
    await page.getByTestId('studio-outline-filter').fill('LAST');
    await page.getByTestId('studio-outline-filter').press('Enter');
    await arrived('## ', drawn ? 'The last' : 'The *last*');
    for (const [nth, line] of ['First', 'Folded', 'Third'].entries()) {
      await panel(page, 'outline');
      await page.getByTestId('studio-outline-filter').fill('');
      await page.getByTestId('studio-outline-item').nth(nth).click();
      await arrived('# ', line);
    }
  });
}

test('a goal is kept for the file on this browser, and says how far it is', async ({ page }) => {
  const { workspaceId, boardId } = await boot(page);
  const fileId = await upload(page, boardId, 'notes.md', '# Notes\n\none two three\n');
  await openStudio(page, studioPath(workspaceId, boardId, fileId));
  await panel(page, 'outline');
  expect(await studioKeys(page, 'localStorage')).toEqual([]);
  await setGoal(page, '10', 'words');
  await expect(page.getByTestId('studio-goal-progress')).toHaveText('5 of 10 (50%)');
  await expect(page.getByTestId('studio-goal-standing')).toHaveText('Words to go: 5');

  await page.getByTestId('studio-inspector-versions').click();
  await panel(page, 'outline');
  await expect(page.getByTestId('studio-goal-progress')).toHaveText('5 of 10 (50%)');
  expect(await studioKeys(page, 'localStorage')).toHaveLength(1);

  await page.getByTestId('studio-goal-clear').click();
  await expect(page.getByTestId('studio-goal-progress')).toHaveCount(0);
  await expect(page.getByTestId('studio-goal-edit')).toBeFocused();
  expect(await studioKeys(page, 'localStorage')).toEqual([]);
});

test('nothing of a goal for a file of the diary is kept on this browser', async ({ page }) => {
  await changedInDiary(page);
  await panel(page, 'outline');
  await setGoal(page, '1,000', 'chars');
  await expect(page.getByTestId('studio-goal-progress')).toContainText('of 1,000');
  await expect(page.getByTestId('studio-goal-unkept')).toBeVisible();
  expect(await studioKeys(page, 'localStorage')).toEqual([]);
});

test('authors not matched are shown alone, and the import is reported in a file', async ({
  page,
}) => {
  await boot(page);
  await goInside(page, `/w/${WORKSPACE}/migrate`);
  const member = (id: string, fullName: string) => ({ id, fullName, username: id });
  const board = {
    name: 'Launch plan',
    members: [member('ext-1', 'Outside One'), member('ext-2', 'Outside Two')],
    cards: [{ id: 'c1', name: 'First', closed: false, attachments: [] }],
  };
  await page.getByTestId('migration-file-input').setInputFiles({
    name: 'launch.json',
    mimeType: 'application/json',
    buffer: Buffer.from(JSON.stringify(board)),
  });
  const card = page.getByTestId('migration-scorecard');
  await expect(card).toHaveAttribute('data-status', 'unmapped_authors');
  await expect(page.getByTestId('migration-score-coverage')).toHaveText('0 of 2 (0%)');

  const rows = page.getByTestId('migration-author-row');
  await page.getByTestId('migration-unmapped-only').click();
  await expect(rows).toHaveCount(2);
  await page.getByTestId('migration-author-select').first().selectOption({ index: 1 });
  await expect(page.getByTestId('migration-score-coverage')).toHaveText('1 of 2 (50%)');
  await expect(rows).toHaveCount(2);
  expect(await overflow(page)).toBeLessThanOrEqual(0);

  await page.getByTestId('migration-commit-button').click();
  await expect(page.getByTestId('launchpad-checklist')).toBeVisible();
  await page.getByTestId('launchpad-check-spaces').check();
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  const report = await savedBy(page, 'launchpad-report-md');
  expect(report.name).toMatch(/^FVOCI.post-migration.verification.report.*\.md$/);
  expect(report.text).toContain('- [x] Open each new space');
  expect(report.text).toContain('- [ ] Check that the items in the new spaces are under');
  // This import has no notices: none are asked to be read.
  expect(report.text).not.toContain('Read the notices');
  expect(report.text).toMatch(/\| Launch plan \| Board \| http:\S+\/boards\/\S+ \|/);
  const summary = await savedBy(page, 'launchpad-report-csv');
  expect(summary.text.startsWith('\uFEFF"Section"')).toBe(true);
  expect(summary.text).toContain('"New spaces","Launch plan","Board"');
});
