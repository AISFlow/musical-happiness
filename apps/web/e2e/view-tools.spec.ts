/**
 * The tools of a view's header, on the app with its in-memory backend: the
 * properties it shows, grouping, the filter, the sort, search, and the files
 * it is saved as. Each is reached the way the layout of the project offers it
 * (`openTool`): by its own button in the whole row, through "…" in the folded
 * one.
 *
 * The seed is the same on every load. The first board of the sidebar is
 * "Project schedule": six cards; its "Status board" is a board and its "Task
 * table" a table without grouping, where the cards are a plain list.
 */
import { readFileSync } from 'node:fs';

import { expect, test, type Page } from '@playwright/test';

import { cards, header, tool } from './board-insights.support.ts';
import { dev } from './shell.support.ts';
import {
  addCondition,
  addSort,
  boardAddress,
  change,
  closeTop,
  counted,
  fields,
  filterEditor,
  filterRows,
  isGroupedBy,
  layout,
  menuItem,
  open,
  openTool,
  patchView,
  properties,
  searchField,
  showView,
  sortEditor,
  stand,
  storedView,
  tick,
  titleValue,
  titles,
  type,
  undo,
} from './view-header.support.ts';

test.describe('what a view shows', () => {
  test('properties are switched on and off, each as it is pressed', async ({ page }) => {
    await open(page, '/', 'Status board');
    const all = await properties(page);
    const phase = all.Phase?.id ?? '';
    await expect.poll(async () => (await fields(page)).shownProperties).not.toContain(phase);

    await openTool(page, 'properties');
    const panel = page.getByTestId('properties-panel');
    const toggle = panel.getByRole('switch', { name: 'Phase' });
    const owner = panel.getByRole('switch', { name: 'Owner' });
    const are = async (phaseOn: boolean, ownerOn: boolean): Promise<void> => {
      await expect(toggle).toHaveAttribute('aria-checked', String(phaseOn));
      await expect(owner).toHaveAttribute('aria-checked', String(ownerOn));
    };
    await are(false, true);
    // The list has the non-relation properties of the board and nothing else: a card always shows
    // its title and the marks of a description and of a checklist, so neither has a switch.
    for (const name of ['Comments and description', 'Title']) {
      await expect(panel.getByRole('switch', { name })).toHaveCount(0);
    }
    await expect(panel.getByRole('switch')).toHaveCount(
      Object.values(all).filter((property) => property.type !== 'relation').length,
    );

    await toggle.click();
    await are(true, true);
    await expect.poll(async () => (await fields(page)).shownProperties).toContain(phase);
    // The list stays open for the next one.
    await owner.click();
    await are(true, false);

    // Each switch was one change: one undo brings Owner back, the next takes Phase out.
    await undo(page);
    await are(true, true);
    await undo(page);
    await are(false, true);
    await expect.poll(async () => (await fields(page)).shownProperties).not.toContain(phase);
  });

  test('grouping by another property starts its columns over, and one undo takes it back', async ({
    page,
  }) => {
    await open(page, '/', 'Status board');
    const all = await properties(page);
    const before = await fields(page);
    expect(before.groupBy).toBe(all.Status?.id);
    // Hide a column, so that there is something for the change to clear.
    const firstStatus = Object.values(all.Status?.options ?? {})[0] ?? '';
    const visibleGroups = before.visibleGroups.filter((id) => id !== firstStatus);
    await patchView(page, { visibleGroups, hiddenGroups: [firstStatus] });

    await openTool(page, 'group');
    const choices = page.getByRole('menuitem');
    const phase = choices.filter({ hasText: 'Phase' });
    await expect(phase).toBeVisible();
    // A board is always grouped: there is no "none" to pick.
    await expect(choices.filter({ hasText: 'Ungroup' })).toHaveCount(0);
    await expect(choices.filter({ hasText: 'Estimated hours' })).toHaveCount(0);
    await phase.click();
    // Picking one closes the list.
    await expect(choices).toHaveCount(0);

    await isGroupedBy(page, all.Phase?.id);
    const after = await fields(page);
    expect(after.visibleGroups).toEqual(['', ...Object.values(all.Phase?.options ?? {})]);
    expect(after.hiddenGroups).toEqual([]);
    if ((await layout(page)) === 'row') {
      await expect(tool(page, 'group')).toHaveAccessibleName(/Group by: Phase/);
    }

    await undo(page);
    await isGroupedBy(page, all.Status?.id);
    await expect
      .poll(() => fields(page))
      .toMatchObject({ visibleGroups, hiddenGroups: [firstStatus] });
  });
});

test.describe('filter', () => {
  /** The filter of the task table, open and empty. */
  async function openFilter(page: Page): Promise<void> {
    await open(page, '/', 'Task table');
    await expect(cards(page)).toHaveCount(6);
    await openTool(page, 'filter');
    await expect(filterEditor(page)).toContainText('No conditions');
  }

  test('options, text and emptiness each change how many cards there are', async ({ page }) => {
    await openFilter(page);

    // Options: ticked in a list that stays open.
    const phase = await addCondition(page, 'Phase');
    const options = phase.locator('[data-slot="property-select"]');
    await expect(phase.locator('[data-slot="filter-condition"]')).toContainText('includes');
    await expect(cards(page)).toHaveCount(6);
    await options.click();
    await tick(page, 'Planning');
    await expect(cards(page)).toHaveCount(2);
    await tick(page, 'Launch');
    await expect(cards(page)).toHaveCount(3);
    await closeTop(page);
    await expect(filterEditor(page)).toBeVisible();
    await expect(counted(page, 'filter')).toHaveText('1');

    // The same options, the other way round.
    await change(phase, 'condition', "doesn't include");
    await expect(cards(page)).toHaveCount(3);

    // Emptiness has nothing to compare with.
    await change(phase, 'condition', 'is empty');
    await expect(cards(page)).toHaveCount(0);
    await expect(options).toHaveCount(0);
    await change(phase, 'condition', 'is not empty');
    await expect(cards(page)).toHaveCount(6);

    // Another property: the condition becomes one its kind of value has.
    await change(phase, 'property', 'Title');
    const title = filterRows(page).first();
    await expect(title.locator('[data-slot="filter-condition"]')).toContainText('is');
    await change(title, 'condition', 'contains');
    await type(titleValue(title), 'THE SC');
    await expect(cards(page)).toHaveCount(2);
    // In whatever order: a line starts with the icon of its card.
    const both = ['Agree on the scope', 'Design the screens'];
    expect(await titles(page)).toEqual(
      expect.arrayContaining(both.map((each): unknown => expect.stringContaining(each))),
    );
  });

  test('a day picked from the calendar, or whether there is one, filters by a date', async ({
    page,
  }) => {
    await open(page);
    // A board with both an updated-time and a date property.
    await open(page, await boardAddress(page, 'Customer contacts'), 'All customers');
    await expect(cards(page)).toHaveCount(5);
    await openTool(page, 'filter');
    const changed = await addCondition(page, 'Last changed at', 'is after');
    const date = changed.locator('[data-slot="filter-date"]');
    await date.click();
    const picker = page.locator('[data-slot="filter-date-picker"]');
    await picker.getByRole('button', { name: 'Today', exact: true }).click();
    await expect(date).not.toContainText('Empty');
    await expect(cards(page)).toHaveCount(0);
    await change(changed, 'condition', 'is before');
    await expect(cards(page)).toHaveCount(5);
    const day: unknown = expect.stringMatching(/^\d{4}-\d{2}-\d{2}$/);
    const before = { condition: 'isBefore', values: [day] };
    await expect.poll(async () => (await fields(page)).filter.filters[0]).toMatchObject(before);

    // Three of the five cards have a next contact date.
    await change(changed, 'property', 'Next contact');
    await change(changed, 'condition', 'is set');
    await expect(cards(page)).toHaveCount(3);
    await expect(date).toHaveCount(0);
  });

  test('several conditions: all of them, or any one; and undo, a step at a time', async ({
    page,
  }) => {
    await openFilter(page);
    const phase = await addCondition(page, 'Phase');
    await phase.locator('[data-slot="property-select"]').click();
    await tick(page, 'Building');
    await closeTop(page);
    await expect(cards(page)).toHaveCount(3);
    // With one condition there is nothing to choose between.
    const match = filterEditor(page).getByRole('radiogroup');
    await expect(match).toHaveCount(0);

    const title = await addCondition(page, 'Title', 'contains');
    await type(titleValue(title), 'the');
    await expect(cards(page)).toHaveCount(1);
    await expect(cards(page)).toContainText('Write the help pages');
    await expect(counted(page, 'filter')).toHaveText('2');

    const everyOne = match.getByRole('radio', { name: 'All conditions' });
    await expect(everyOne).toBeChecked();
    await match.getByRole('radio', { name: 'Any condition' }).click();
    await expect(cards(page)).toHaveCount(5);
    await expect.poll(async () => (await fields(page)).filter.operation).toBe('or');

    // Undo: back to "all", then the text goes, then the condition on the title.
    await undo(page);
    await expect(cards(page)).toHaveCount(1);
    await expect(everyOne).toBeChecked();
    await undo(page);
    await expect(cards(page)).toHaveCount(3);
    await expect(titleValue(title)).toHaveValue('');

    // A person: the members of the board, ticked like options.
    await change(title, 'property', 'Owner');
    await title.locator('[data-slot="property-person"]').click();
    const people = page.getByRole('option');
    await expect(people.nth(2)).toBeVisible();
    await people.first().click();
    await closeTop(page);
    const owner = { values: [expect.any(String)] };
    await expect.poll(async () => (await fields(page)).filter.filters[1]).toMatchObject(owner);
  });
});

test.describe('sort', () => {
  test('several sorts apply in their order, each in its direction', async ({ page }) => {
    await open(page, '/', 'Task table');
    await patchView(page, { sort: [] });
    await expect.poll(async () => (await fields(page)).sort).toEqual([]);
    await expect(cards(page)).toHaveCount(6);
    const phaseId = (await properties(page)).Phase?.id ?? '';
    const ascending = [
      'Agree on the scope',
      'Build',
      'Design the screens',
      'Launch',
      'Test',
      'Write the help pages',
    ];
    const descending = [...ascending].reverse();

    await openTool(page, 'sort');
    await expect(sortEditor(page)).toContainText('No sort');
    await expect(page.getByTestId('sort-notice')).toHaveCount(0);

    await addSort(page, 'Title');
    await stand(page, ascending);
    // A table is one of the views whose cards are dragged: the editor says what the sort turns off.
    await expect(page.getByTestId('sort-notice')).toContainText('cannot be dragged');
    await expect(counted(page, 'sort')).toHaveText('1');

    // Reversed.
    const byTitle = sortEditor(page).locator('[data-sort="__title"]');
    await byTitle.getByRole('button', { name: /Title: Ascending/ }).click();
    await expect(byTitle.getByRole('button', { name: /Title: Descending/ })).toBeVisible();
    await stand(page, descending);

    // A second sort only orders what the first leaves equal: here nothing.
    await addSort(page, 'Phase');
    await stand(page, descending);
    await expect
      .poll(async () => (await fields(page)).sort)
      .toEqual([
        { propertyId: '__title', reversed: true },
        { propertyId: phaseId, reversed: false },
      ]);

    // Moved up, the phase decides first and the title, still reversed, within it.
    const byPhase = sortEditor(page).locator(`[data-sort="${phaseId}"]`);
    const up = byPhase.getByRole('button', { name: 'Move Phase up' });
    const down = byPhase.getByRole('button', { name: 'Move Phase down' });
    await expect(down).toBeDisabled();
    await up.click();
    await expect(sortEditor(page).getByRole('status')).toHaveText('Phase is now number 1 of 2.');
    await expect(up).toBeDisabled();
    // The focus went with the line, to the button that still works.
    await expect(down).toBeFocused();
    await stand(page, [
      'Write the help pages',
      'Test',
      'Build',
      'Launch',
      'Design the screens',
      'Agree on the scope',
    ]);

    // A property is sorted by once: it is no longer offered.
    const add = sortEditor(page).locator('[data-tool="add-sort"]');
    await add.click();
    await expect(menuItem(page, 'Status')).toBeVisible();
    await expect(menuItem(page, 'Phase')).toHaveCount(0);
    await closeTop(page);

    // Removed: the title alone again. The focus is not left on a button that is gone.
    await byPhase.getByRole('button', { name: 'Remove the sort by Phase' }).click();
    await expect(byPhase).toHaveCount(0);
    await expect(add).toBeFocused();
    await stand(page, descending);

    await undo(page);
    await expect(sortEditor(page).locator('[data-sort]')).toHaveCount(2);
  });
});

test.describe('search', () => {
  test('narrows the cards as it is typed; closing it brings them back', async ({ page }) => {
    await open(page, '/', 'Task table');
    await expect(cards(page)).toHaveCount(6);
    const folded = (await layout(page)) === 'folded';
    // By its element: while the folded row has it away, it has no role to be found by.
    const field = header(page).locator('input[type="search"]');

    // Away until its button is pressed, in either row.
    await expect(field).toBeHidden();
    await tool(page, 'search').click();
    await expect(field).toBeFocused();
    if (folded) {
      // The row is the search field now.
      await expect(searchField(page)).toBeVisible();
      const covered = await header(page).evaluate((element) => {
        const search = element.querySelector('[data-testid="view-search"]');
        const onTop = (selector: string): boolean => {
          const box = element.querySelector(selector)?.getBoundingClientRect();
          if (!box) return false;
          const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
          return search?.contains(hit) ?? false;
        };
        return {
          wide: search?.getBoundingClientRect().width === element.getBoundingClientRect().width,
          views: onTop('[data-tool="views"]'),
          filter: onTop('[data-tool="filter"]') || !element.querySelector('[data-tool="filter"]'),
        };
      });
      expect(covered).toEqual({ wide: true, views: true, filter: true });
    }

    await field.pressSequentially('the sc');
    await expect(cards(page)).toHaveCount(2);
    await field.pressSequentially('o');
    await expect(cards(page)).toHaveCount(1);
    await expect(cards(page)).toContainText('Agree on the scope');
    // Search is the reader's own: nothing of it is stored in the view.
    expect(JSON.stringify(await storedView(page))).not.toContain('the sco');

    if (folded) {
      await header(page).getByRole('button', { name: 'Close search' }).click();
      await expect(tool(page, 'views')).toBeVisible();
    } else {
      // In the whole row the field is where its button was, and the button of the views
      // stays as it was; Escape gives the search its button back.
      await expect(tool(page, 'search')).toHaveCount(0);
      await expect(tool(page, 'views')).toHaveText('Task table');
      await field.press('Escape');
    }
    await expect(field).toBeHidden();
    await expect(tool(page, 'search')).toBeFocused();
    await expect(field).toHaveValue('');
    await expect(cards(page)).toHaveCount(6);

    // Another view starts without the search.
    await tool(page, 'search').click();
    await expect(field).toBeFocused();
    await field.fill('scope');
    await expect(cards(page)).toHaveCount(1);
    if (folded) {
      // While the field covers the row, what is under it is out of reach.
      await expect(header(page).locator('[inert] [data-tool="more"]')).toHaveCount(1);
      await page.goBack();
    } else {
      await showView(page, 'Status board');
    }
    await expect(field).toHaveValue('');
  });
});

test.describe('the file of a view', () => {
  /** Saves the view shown through a line of "…", and gives the name and the text of the file. */
  async function save(page: Page, name: string): Promise<{ name: string; text: string }> {
    await tool(page, 'more').click();
    const [download] = await Promise.all([
      page.waitForEvent('download'),
      page.getByRole('menuitem', { name }).click(),
    ]);
    // Saved where the test keeps its files: a browser run elsewhere (WebKit) has no path of it here.
    const saved = test.info().outputPath(download.suggestedFilename());
    await download.saveAs(saved);
    // WebKit writes the spaces of a name it is given as underscores.
    const given = download.suggestedFilename().replaceAll('_', ' ');
    return { name: given, text: readFileSync(saved, 'utf8') };
  }

  test('"…" saves the cards the view shows, named and guarded, as a spreadsheet reads them', async ({
    page,
  }) => {
    await open(page, '/', 'Task table');
    // The reader owns "Build".
    await (
      await dev(page)
    ).evaluate(async ({ workspace: { board, me } }) => {
      const owner = board?.board?.cardProperties.find((property) => property.name === 'Owner');
      const build = board?.cards.find((card) => card.title === 'Build');
      if (!board || !me || !owner || !build) throw new Error('no Owner, or no card "Build"');
      await board.setCardProperty(build.id, owner.id, me.id);
    });
    // The first row that names "Build" is its own; those after it come after it.
    await expect(cards(page).filter({ hasText: 'Build' }).first()).toBeVisible();

    const { name, text } = await save(page, 'Export to CSV');
    expect(name).toBe('Project schedule - Task table.csv');
    // UTF-8 said once at the start, then lines ended by CRLF.
    expect(text.startsWith('\uFEFF')).toBe(true);
    const lines = text.slice(1).split('\r\n');
    expect(lines[0]).toBe(
      '"Title","Status","Phase","Owner","Period","Comes after","Estimated hours","Milestone"',
    );
    expect(lines).toHaveLength(8);
    const build = lines.find((each) => each.startsWith('"Build"')) ?? '';
    // The owner by name, never by identifier; the card before it by its title; hours a number,
    // the only cell not quoted.
    expect(build).not.toMatch(/[0-9a-f]{8}-[0-9a-f]{4}-/);
    expect(build).toContain(',"Design the screens",80,"FALSE"');
    expect(build.split(',')[3]).toMatch(/^"[^"]+"$/);
    expect(lines.find((each) => each.startsWith('"Launch"'))).toMatch(/,4,"TRUE"$/);
  });

  test('"…" saves the dated cards the view shows as a calendar, each linked to its card', async ({
    page,
  }) => {
    await open(page, '/', 'Task table');
    const { name, text } = await save(page, 'Export to a calendar (.ics)');
    expect(name).toBe('Project schedule - Task table.ics');
    expect(text.startsWith('BEGIN:VCALENDAR\r\nVERSION:2.0\r\n')).toBe(true);
    expect(text.endsWith('END:VCALENDAR\r\n')).toBe(true);
    const events = text.split('BEGIN:VEVENT\r\n').slice(1);
    expect(events.length).toBeGreaterThan(0);
    for (const event of events) {
      // A day is a date, a moment a time in UTC; each event leads back to its card.
      expect(event).toMatch(/^UID:[^\r]+@fvoci\r\n/);
      expect(event).toMatch(/\r\nDTSTART(;VALUE=DATE:\d{8}|:\d{8}T\d{6}Z)\r\n/);
      expect(event).toMatch(/\r\nSUMMARY:[^\r]+\r\n/);
      expect(event).toContain(`\r\nURL:${new URL(page.url()).origin}/`);
    }
  });

  test('the file has the cards the search leaves, in the order of the view', async ({ page }) => {
    await open(page, '/', 'Task table');
    // In the folded row the search takes the row, "…" with it, while it is open.
    test.skip((await layout(page)) !== 'row', 'the folded row has the search or "…", not both');
    await tool(page, 'search').click();
    await searchField(page).fill('the');
    await expect.poll(() => cards(page).count()).toBeLessThan(6);
    const shown = await titles(page);
    const { text } = await save(page, 'Export to CSV');
    const saved = text.slice(1).split('\r\n').slice(1, -1);
    expect(saved).toHaveLength(shown.length);
    for (const [at, row] of saved.entries()) {
      const title = row.split('","')[0]?.replace(/^"/, '') ?? '';
      expect(title.toLowerCase()).toContain('the');
      expect(shown[at]).toContain(title);
    }
  });
});
