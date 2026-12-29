/**
 * How long the open cards have waited, in the board insights, and what an admin
 * can look into of the board's automations: a finding over the rules, and a
 * change tried on one card and on a few. On a desktop and on a
 * phone (390 × 844), where every control is a finger's size and nothing is wider
 * than the screen. The world in memory has no automations: the page is given
 * some before it starts, which answer from the board as the server would.
 */
import { readFile } from 'node:fs/promises';

import { expect, test, type Locator, type Page } from '@playwright/test';

import type { Card, PropertyTemplate } from '../src/lib/logic/wire.ts';
import type { BoardAutomations } from '../src/lib/state/board-automation-types.ts';

import {
  cards,
  chart,
  drill,
  insights,
  labels,
  marks,
  openInsights,
} from './board-insights.support.ts';
import { dialog as cardDialog } from './kanban.support.ts';
import { showView, tabTo } from './view-header.support.ts';

test.use({ timezoneId: 'Asia/Seoul', locale: 'en-US' });
test.describe.configure({ timeout: 60_000 });

const DAY = 86_400_000;
/** Noon on Wednesday 16 December 2026 in Seoul. */
const NOW = Date.UTC(2026, 11, 16, 3);
/** The seed's first board, "Project schedule": the days since each open card was edited. */
const AGES = {
  Launch: 40,
  Build: 20,
  Test: 10,
  'Write the help pages': 5,
  'Design the screens': 1,
};

interface Dev {
  backend: {
    patchContainer: (boardId: string, patch: object) => Promise<unknown>;
    boardAutomations?: () => Promise<Partial<BoardAutomations>>;
  };
  workspace: {
    board: {
      boardId: string;
      board: { cardProperties: PropertyTemplate[] };
      cards: Card[];
      setCardProperty: (cardId: string, propertyId: string, value: unknown) => Promise<void>;
    };
  };
}

/** Gives the page two rules that write "Status" on the same event, in the browser as the app starts. */
function install(): void {
  let dev: Dev | undefined;
  const read = () => {
    const board = dev?.workspace.board;
    const status = board?.board.cardProperties.find((one) => one.name === 'Status');
    if (!board || !status) throw new Error('no board with a Status');
    const to = (label: string) => status.options.find((one) => one.label === label)?.id ?? '';
    return { board, status, to };
  };
  const rule = (id: string, name: string, label: string) => ({
    ...{ id, name, boardId: read().board.boardId, enabled: true, paused: null, timeZone: 'UTC' },
    ...{ conditions: [], ownerId: 'u', createdBy: 'u', createdAt: 1, updatedAt: 1 },
    trigger: { type: 'commentAdded' as const },
    actions: [
      { type: 'moveToColumn' as const, propertyId: read().status.id, optionId: read().to(label) },
    ],
  });
  const set = (before: unknown, label: string) => [
    { type: 'set' as const, propertyId: read().status.id, before, after: read().to(label) },
  ];
  const automations: Partial<BoardAutomations> = {
    list: () => Promise.resolve([rule('r1', 'Close it', 'Done'), rule('r2', 'Hold it', 'Blocked')]),
    dryRun: (_workspace, _board, cardId) => {
      const { board, status, to } = read();
      const held = board.cards.find((one) => one.id === cardId)?.fields.properties[status.id];
      const done = held === to('Done');
      return Promise.resolve([
        {
          ...{ automationId: 'r1', name: 'Close it' },
          ...(done
            ? { verdict: 'conditionsUnmet' as const, effects: [] }
            : { verdict: 'fires' as const, effects: set(held, 'Done') }),
        },
        { automationId: 'r2', name: 'Hold it', verdict: 'fires', effects: set(held, 'Blocked') },
      ]);
    },
  };
  Object.defineProperty(window, 'fvociDev', {
    get: () => dev,
    set: (made: Dev) => {
      made.backend.boardAutomations = () => Promise.resolve(automations);
      dev = made;
    },
  });
}

/** The first board's table, on a phone's screen in the `mobile` project. */
async function open(page: Page, project: string): Promise<void> {
  test.skip(project === 'middle', 'a desktop and a phone');
  if (project === 'mobile') await page.setViewportSize({ width: 390, height: 844 });
  await page.addInitScript(install);
  await page.clock.setFixedTime(NOW - 41 * DAY);
  await page.goto('/');
  await showView(page, 'Task table');
  await expect(cards(page)).toHaveCount(6);
}

/** On a phone, the controls in `root` that a finger cannot hit, and whether it is wider than the screen. */
async function fits(root: Locator, project: string): Promise<void> {
  if (project !== 'mobile') return;
  const wrong = await root.evaluate((element) => [
    // A switch is pressed by its label too.
    ...[
      ...element.querySelectorAll('button:not([role=switch]), select, input, [role="button"]'),
      ...element.querySelectorAll('label:has([role=switch])'),
    ].flatMap((one) => {
      const { width, height } = one.getBoundingClientRect();
      if (width === 0 || (width >= 43.5 && height >= 43.5)) return [];
      return [`${one.outerHTML.slice(0, 90)}: ${width}×${height}px`];
    }),
    ...(element.scrollWidth > element.clientWidth + 1 ? ['wider than its box'] : []),
    ...(document.documentElement.scrollWidth > innerWidth ? ['wider than the screen'] : []),
  ]);
  expect(wrong).toEqual([]);
}

test('the open cards by how long they have waited, a band and a group looked into', async ({
  page,
}, info) => {
  await open(page, info.project.name);
  for (const [title, days] of Object.entries(AGES)) {
    await page.clock.setFixedTime(NOW - days * DAY);
    await page.evaluate(async (named) => {
      const { board } = (window as unknown as { fvociDev: Dev }).fvociDev.workspace;
      const owner = board.board.cardProperties.find((one) => one.name === 'Owner')?.id ?? '';
      const card = board.cards.find((one) => one.title === named)?.id ?? '';
      await board.setCardProperty(card, owner, '');
    }, title);
  }
  await page.clock.setFixedTime(NOW);
  await page.evaluate(async () => {
    const { backend, workspace } = (window as unknown as { fvociDev: Dev }).fvociDev;
    const { boardId, board } = workspace.board;
    const status = board.cardProperties.find((one) => one.name === 'Status');
    const done = status?.options.find((one) => one.label === 'Done')?.id;
    const doneWhen = { kind: 'option', propertyId: status?.id, optionIds: [done] };
    await backend.patchContainer(boardId, { doneWhen });
  });
  await openInsights(page, 'auto');
  await insights(page).getByTestId('insights-group-by').selectOption({ label: 'Status' });
  const aging = insights(page).getByTestId('insights-aging');
  await expect(aging.getByTestId('insights-aging-spread').locator('dd')).toHaveText([
    '10 days',
    '28 days',
  ]);
  await expect(aging.getByTestId('insights-aging-done')).toHaveText('Done cards left out: 1');
  const bars = marks(page, 'insights-aging-bars');
  expect(await labels(bars)).toEqual([
    'Under 3 days: 1 (20%)',
    '3–7 days: 1 (20%)',
    '8–14 days: 1 (20%)',
    '15–30 days: 1 (20%)',
    'Over 30 days: 1 (20%)',
  ]);

  // A band by the keyboard, the pointer out of the way of what scrolls, and back by a card of it.
  await page.mouse.move(0, 0);
  await bars.first().focus();
  await page.keyboard.press('End');
  await expect(chart(page, 'insights-aging-bars-readout')).toHaveText('Over 30 days: 1 (20%)');
  await page.keyboard.press('Enter');
  await expect(drill(page).getByTestId('insights-drill-card')).toHaveText(['Launch']);
  await drill(page).getByTestId('insights-drill-card').click();
  await expect(cardDialog(page)).toContainText('Launch');
  await page.goBack();
  await expect(cardDialog(page)).toHaveCount(0);

  // The group that has stood still the longest: its stale cards, then the view narrowed to it.
  await openInsights(page, 'auto');
  const planned = aging.locator('[data-group]').first();
  await expect(planned).toContainText(/Planned\s+Bottleneck/);
  await planned.getByRole('button', { name: '“Planned” over 14 days: 2' }).click();
  await expect(drill(page).getByTestId('insights-drill-card')).toHaveText(['Launch', 'Build']);
  await fits(insights(page), info.project.name);
  // A narrow column breaks its heading between words, never inside one.
  const count = aging.getByRole('columnheader', { name: 'Cards', exact: true });
  const lines = await count.evaluate((one) => {
    const words = document.createRange();
    words.selectNodeContents(one);
    return words.getClientRects().length;
  });
  expect(lines).toBe(1);

  const saving = page.waitForEvent('download');
  await insights(page).getByTestId('insights-aging-svg').click();
  const file = info.outputPath('aging.svg');
  await (await saving).saveAs(file);
  const svg = await readFile(file, 'utf8');
  expect(svg).toContain('Bottleneck by Status: Planned (median 15 days since last edit');
  expect(svg).not.toMatch(/var\(|\s(class|style|role|data-[a-z]+)=/);

  await aging.getByTestId('insights-aging-created').click();
  await expect(bars.last()).toHaveAttribute('aria-label', 'Over 30 days: 5 (100%)');
  await planned.getByRole('button', { name: 'Filter the view to “Planned”' }).click();
  await expect(insights(page)).toHaveCount(0);
  await expect(cards(page)).toHaveCount(4);
});

test('the rules looked into: a finding, one card tried and a sample', async ({ page }, info) => {
  const phone = info.project.name;
  await open(page, phone);
  await page.getByRole('button', { name: 'View menu' }).click();
  await page.locator('[data-action="automations"]').click();
  const sheet = page.getByTestId('automations');
  await expect(sheet.getByTestId('automation-notices')).toContainText(
    '“Close it” and “Hold it” can run on the same event and write the same property (Status).',
  );
  await expect(sheet.getByTestId('automation-notice-chip')).toHaveText(['Overlap', 'Overlap']);
  await fits(sheet, phone);

  await sheet.getByTestId('automation-try').click();
  await sheet.getByTestId('automation-dry-run-card').selectOption({ label: 'Build' });
  await sheet.getByTestId('automation-dry-run-go').click();
  const change = sheet.locator('[data-verdict="fires"]').first().locator('[data-effect="set"]');
  await expect(change).toHaveText(/^\s*Status:\s+Planned\s+→\s+Done\s*$/);
  await fits(sheet, phone);

  // The sample by the keyboard alone.
  await sheet.getByTestId('automation-try-on-card').focus();
  await tabTo(page, sheet.getByTestId('automation-try-on-sample'));
  await page.keyboard.press('Enter');
  await tabTo(page, sheet.getByTestId('automation-dry-run-go'));
  await page.keyboard.press('Enter');
  await expect(sheet.getByTestId('automation-dry-run-said')).toHaveText(
    'Cards tried: 5. Rules that would run on at least one: 2.',
  );
  const rows = sheet.getByTestId('automation-sample-matrix').locator('tbody tr');
  await expect(rows.locator('.count')).toHaveText(['4 of 5', '5 of 5']);
  await expect(sheet.getByTestId('automation-sample-legend')).toHaveText(/^a\. \S/);
  await expect(rows.first().locator('[data-verdict="conditionsUnmet"]')).toHaveCount(1);
  await expect(
    sheet.getByTestId('automation-sample-changes').locator('[data-effect="set"]'),
  ).toHaveCount(9);
  await fits(sheet, phone);
});
