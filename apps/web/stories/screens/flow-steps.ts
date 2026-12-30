/**
 * How the stories of what came with 2.0 are brought to what they show (`onReady` of the shell),
 * and what this browser keeps for them before they are opened (`beforeEach`).
 */
import { expect, waitFor } from 'storybook/test';

import { writeStored } from '$lib/device-storage.ts';
import { keepBudget } from '$lib/features/document-studio/studio-budget.ts';
import { lookKey } from '$lib/state/view-looks.ts';

import {
  choose,
  clickTrigger,
  openViewMoreAction,
  reveal,
  storyLocale,
  typeInto,
} from './actions.ts';
import {
  bi,
  STORY_BOARD_ID,
  STORY_CARD_IDS,
  STORY_READER_ID,
  STORY_STUDIO_FILE_ID,
  STORY_TEAM_WS_ID,
  STORY_VIEW_IDS,
  STORY_WIKI_ID,
} from './ids.ts';
import { SCREEN_TIMEOUT, waitForScreenReady, waitForSelector, type Played } from './wait.ts';

type Opener = (root: HTMLElement, signal: AbortSignal) => Promise<void>;

const byId = (testId: string): string => `[data-testid="${testId}"]`;

async function bringToView(root: ParentNode, testId: string, signal: AbortSignal): Promise<void> {
  const part = await waitForSelector(root, byId(testId), signal);
  reveal(part);
}

/** How many cards are chosen to be changed at once. */
export const CHOSEN_CARDS = 4;

/** Chooses the first cards of the list, which brings the bar that changes them all. */
export const chooseCards: Opener = async (root, signal) => {
  await waitForSelector(root, byId('my-work-choose'), signal);
  const boxes = [...root.querySelectorAll<HTMLElement>(byId('my-work-choose'))];
  for (const box of boxes.slice(0, CHOSEN_CARDS)) box.click();
  await waitForSelector(root, byId('my-work-batch'), signal);
};

/** Unfolds the year of the catalog, and narrows the shelf under it to one of its regions. */
export const openRecap: Opener = async (root, signal) => {
  const recap = await waitForSelector(root, byId('catalog-recap'), signal);
  const fold = await waitForSelector(recap, 'button', signal);
  if (fold.getAttribute('aria-expanded') !== 'true') fold.click();
  await choose(root, `${byId('catalog-year')}:has(option[value="2026"])`, '2026', signal);
  await clickTrigger(root, `${byId('catalog-recap-region')}:enabled`, signal);
  await waitForSelector(root, `${byId('catalog-recap-region')}[aria-pressed="true"]`, signal);
  reveal(recap);
};

/** The figures are of all four entries of the year, and the shelf holds the two of the region. */
export async function readsRecap({ canvasElement }: Played): Promise<void> {
  await waitForScreenReady(canvasElement);
  await waitForSelector(canvasElement, byId('catalog-recap-export'));
  await expect(await waitForSelector(canvasElement, byId('catalog-recap-total'))).toHaveTextContent(
    /^4$/,
  );
  await waitFor(() => expect(canvasElement.querySelectorAll(byId('catalog-card')).length).toBe(2), {
    timeout: SCREEN_TIMEOUT,
  });
}

/** Tries the rules of the board on a card, which says what each would change and writes nothing. */
export const tryRules: Opener = async (root, signal) => {
  await openViewMoreAction(root, 'automations', signal);
  await clickTrigger(document, `${byId('automation-try')}:enabled`, signal);
  const card = `${byId('automation-dry-run-card')}:has(option[value="${STORY_CARD_IDS.searchIndex}"])`;
  await choose(document, card, STORY_CARD_IDS.searchIndex, signal);
  await clickTrigger(document, `${byId('automation-dry-run-go')}:enabled`, signal);
  const first = await waitForSelector(document, '[data-verdict="fires"]', signal);
  reveal(first);
};

/** The insights of the board, at how long its cards have waited and where they are stuck. */
export const openAging: Opener = async (root, signal) => {
  await waitForSelector(root, byId('board-page'), signal);
  const direct = root.querySelector<HTMLElement>(`${byId('view-header')} [data-tool="insights"]`);
  if (direct) direct.click();
  else await openViewMoreAction(root, 'insights', signal);
  await bringToView(document, 'insights-bottleneck', signal);
};

/** Opens what the days to come hold of the deck, all of whose cards it asks to be read. */
export const openForecast: Opener = async (root, signal) => {
  await clickTrigger(root, byId('fsrs-forecast-toggle'), signal);
  await waitForSelector(root, byId('fsrs-forecast-body'), signal);
  root.querySelector<HTMLElement>(byId('fsrs-forecast-read-all'))?.click();
  await bringToView(root, 'fsrs-forecast-detail', signal);
};

/** Shows the longest chain of the plan, beside the days it was first given (`keepBaseline`). */
export const showCriticalPath: Opener = async (root, signal) => {
  await clickTrigger(root, byId('gantt-critical'), signal);
  await waitForSelector(root, '[data-critical="true"], [data-critical=""]', signal);
};

/** The plan as it was a week ago, when some cards were to be done sooner. */
export function keepBaseline(): () => void {
  const { releaseChecklist, mobileDrawer, offlineSync, searchIndex, designTokens, fieldAudit } =
    STORY_CARD_IDS;
  const cards: Readonly<Record<string, readonly [string, string]>> = {
    [designTokens]: ['2026-11-05', '2026-11-08'],
    [mobileDrawer]: ['2026-11-10', '2026-11-12'],
    [releaseChecklist]: ['2026-11-09', '2026-11-11'],
    [offlineSync]: ['2026-11-11', '2026-11-13'],
    [fieldAudit]: ['2026-11-13', '2026-11-13'],
    [searchIndex]: ['2026-11-14', '2026-11-17'],
  };
  const view = `${STORY_TEAM_WS_ID}:${STORY_BOARD_ID}:${STORY_VIEW_IDS.gantt}`;
  const key = lookKey(STORY_READER_ID, 'gantt-baseline', view);
  const baseline = { version: 1, takenOn: '2026-11-06', property: 'due', cards };
  writeStored(key, JSON.stringify(baseline));
  return () => {
    writeStored(key, null);
  };
}

/** What is made of the highlights of an article, with the colours and words that narrow them. */
export const seeHighlights: Opener = (root, signal) =>
  bringToView(root, 'reader-highlights', signal);

/** How fast the goal is met, and what its boards say of it: below the goal in a narrow pane. */
export const seeForecast: Opener = (root, signal) => bringToView(root, 'goal-linked', signal);

/** The entries of the journal by tag, reference and seal: over the entry in a narrow pane. */
export const openTimeline: Opener = async (root, signal) => {
  await waitForSelector(root, byId('journal-screen'), signal);
  root.querySelector<HTMLElement>(byId('journal-open-timeline'))?.click();
  await clickTrigger(root, byId('journal-filter-sealed'), signal);
  await clickTrigger(root, byId('journal-reference-filter'), signal);
};

/** Opened from the entry itself, whose button stays where it is as the pane narrows. */
export const openTemplates: Opener = async (root, signal) => {
  await clickTrigger(
    root,
    `${byId('journal-entry-view')} ${byId('journal-template-open')}`,
    signal,
  );
  await waitForSelector(document, byId('journal-template'), signal);
};

/** Fills in what the form asks for but its consent, which is given last. */
export async function fillForm(root: HTMLElement): Promise<void> {
  const locale = storyLocale();
  const summary = bi(locale, 'Show the plan on the lock screen', '잠금 화면에서 계획 보기');
  await typeInto(root, byId('intake-title'), summary);
  await choose(root, `${byId('intake-field')}[data-property="priority"] select`, 'p1');
}

/** A guest in London takes a time of a host in Seoul. */
export async function takeSlotFromLondon(root: HTMLElement): Promise<void> {
  await choose(root, byId('booking-zone'), 'Europe/London');
  await waitForSelector(root, byId('booking-slot-host-start'));
  await clickTrigger(root, byId('booking-slot'));
  const host = await waitForSelector(root, byId('booking-slot-host'));
  reveal(host);
}

/** How long the document of the studio is meant to be: a page of A4. */
export function keepLengthGoal(): () => void {
  const place = {
    userId: STORY_READER_ID,
    containerId: STORY_WIKI_ID,
    fileId: STORY_STUDIO_FILE_ID,
  };
  keepBudget(place, { unit: 'chars', target: 1800 });
  return () => {
    keepBudget(place, undefined);
  };
}

/** The panel of the studio with how long the document is; over the document on a narrow screen. */
export const openLength: Opener = async (root, signal) => {
  await waitForSelector(root, byId('studio-text-field'), signal);
  if (!root.querySelector(byId('studio-inspector'))) {
    await clickTrigger(root, byId('studio-inspector-toggle'), signal);
  }
  await bringToView(root, 'studio-goal-progress', signal);
};

/** A board of another tool, with a member this workspace has and one it has not. */
const exported = (): object => {
  const locale = storyLocale();
  const card = (en: string, ko: string, attachments: number): object => ({
    name: bi(locale, en, ko),
    closed: false,
    attachments: Array.from({ length: attachments }, (_, at) => ({ id: `file-${at}` })),
  });
  return {
    name: bi(locale, 'Launch board', '출시 보드'),
    members: [
      {
        id: 'member-1',
        fullName: bi(locale, 'Minjun Lee', '이민준'),
        email: 'minjun@example.test',
      },
      { id: 'member-2', fullName: bi(locale, 'Jiwoo Choi', '최지우'), email: 'jiwoo@example.test' },
    ],
    cards: [
      card('Collect the launch photos', '출시 사진 모으기', 2),
      card('Book the venue', '행사장 예약', 0),
      card('Send the invitations', '초대장 보내기', 1),
      card('Print the name tags', '이름표 인쇄', 0),
    ],
  };
};

/** Gives the hub a board of another tool, and stops at what it says before anything is brought in. */
export const inspectExport: Opener = async (root, signal) => {
  const input = await waitForSelector<HTMLInputElement>(root, byId('migration-file-input'), signal);
  const files = new DataTransfer();
  files.items.add(new File([JSON.stringify(exported())], 'launch-board.json'));
  input.files = files.files;
  input.dispatchEvent(new Event('change', { bubbles: true }));
  await waitForSelector(root, byId('migration-scorecard'), signal);
};
