/**
 * How the stories of what came with 2.0 are brought to what they show (`onReady` of the shell),
 * what this browser keeps for them before they are opened (`keep`), and what they ask of a
 * screen that is more than what is on it (`play`).
 */
import { expect, waitFor } from 'storybook/test';

import { writeStored } from '$lib/device-storage.ts';
import { CHARACTERS_A_PAGE, keepBudget } from '$lib/features/document-studio/studio-budget.ts';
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
import { SCREEN_TIMEOUT, shows, waitForScreenReady, waitForSelector, type Played } from './wait.ts';

type Opener = (root: HTMLElement, signal: AbortSignal) => Promise<void>;

const byId = (testId: string): string => `[data-testid="${testId}"]`;

async function bringToView(root: ParentNode, testId: string, signal: AbortSignal): Promise<void> {
  const part = await waitForSelector(root, byId(testId), signal);
  reveal(part);
}

/** How many cards are chosen to be changed at once. */
const CHOSEN_CARDS = 4;

/** Chooses the first cards of the list, which brings the bar that changes them all. */
export const chooseCards: Opener = async (root, signal) => {
  await waitForSelector(root, byId('my-work-choose'), signal);
  const boxes = [...root.querySelectorAll<HTMLElement>(byId('my-work-choose'))];
  for (const box of boxes.slice(0, CHOSEN_CARDS)) box.click();
  await waitForSelector(root, byId('my-work-batch'), signal);
};

/** The two weeks ahead over the list, and the bar that says how many of its cards are chosen. */
export async function readsTriage(played: Played): Promise<void> {
  await shows(['my-work-horizon', 'my-work-list'])(played);
  const count = await waitForSelector(played.canvasElement, byId('my-work-batch-count'));
  await expect(count.textContent).toMatch(new RegExp(String.raw`\b${String(CHOSEN_CARDS)}(?!\d)`));
}

/**
 * Unfolds the year of the catalog, and narrows the shelf under it to one of its regions. On a phone
 * the year is longer than the pane, and is shown at its end, where it is exported.
 */
export const openRecap: Opener = async (root, signal) => {
  const recap = await waitForSelector(root, byId('catalog-recap'), signal);
  const fold = await waitForSelector(recap, 'button', signal);
  if (fold.getAttribute('aria-expanded') !== 'true') fold.click();
  await choose(root, `${byId('catalog-year')}:has(option[value="2026"])`, '2026', signal);
  await clickTrigger(root, `${byId('catalog-recap-region')}:enabled`, signal);
  await waitForSelector(root, `${byId('catalog-recap-region')}[aria-pressed="true"]`, signal);
  reveal(recap);
  await bringToView(recap, 'catalog-recap-export', signal);
};

/**
 * The figures are of all four entries of the year, and the shelf holds the two of the region. Of
 * the shelf of books alone both are of its one book, and then as the story was opened.
 */
export async function readsRecap({ canvasElement }: Played): Promise<void> {
  const holds = (total: number, cards: number): Promise<void> =>
    waitFor(
      async () => {
        const said = canvasElement.querySelector(byId('catalog-recap-total'))?.textContent;
        await expect([said, canvasElement.querySelectorAll(byId('catalog-card')).length]).toEqual([
          String(total),
          cards,
        ]);
      },
      { timeout: SCREEN_TIMEOUT },
    );
  const press = (selector: string): Promise<void> => clickTrigger(canvasElement, selector);
  await waitForScreenReady(canvasElement);
  await waitForSelector(canvasElement, byId('catalog-recap-export'));
  await holds(4, 2);
  await press(`${byId('catalog-recap-region')}[aria-pressed="true"]`);
  const books = bi(storyLocale(), 'Systems & Design Shelf', '시스템 · 설계 도서');
  const shelves = [...canvasElement.querySelectorAll<HTMLElement>(byId('catalog-chip'))];
  shelves.find((shelf) => shelf.textContent.includes(books))?.click();
  await holds(1, 1);
  await press(byId('catalog-chip-all'));
  await holds(4, 4);
  await press(`${byId('catalog-recap-region')}:enabled`);
  await holds(4, 2);
}

/** Tries the rules on a card, which says what each would change and writes nothing. */
async function tryOn(cardId: string, signal?: AbortSignal): Promise<HTMLElement> {
  const card = `${byId('automation-dry-run-card')}:has(option[value="${cardId}"])`;
  await choose(document, card, cardId, signal);
  await clickTrigger(document, `${byId('automation-dry-run-go')}:enabled`, signal);
  return waitForSelector(document, '[data-verdict="fires"]', signal);
}

/** Tries the rules of the board on a card of its backlog. */
export const tryRules: Opener = async (root, signal) => {
  await openViewMoreAction(root, 'automations', signal);
  await clickTrigger(document, `${byId('automation-try')}:enabled`, signal);
  reveal(await tryOn(STORY_CARD_IDS.searchIndex, signal));
};

/** What the rules that would run change, each as `before → after`, and whom they tell. */
const saidOfTrial = (): string[] =>
  [...document.querySelectorAll('[data-effect="set"], [data-effect="notified"]')].map((effect) => {
    const sides = [...effect.querySelectorAll('[data-side]')].map((side) =>
      side.textContent.trim(),
    );
    return sides.length > 0 ? sides.join(' → ') : effect.textContent.trim();
  });

/**
 * The second rule goes on from where the first left the card, and from the card itself where it
 * left it alone or is off; whoever has the card is told. Then it is as the story was opened.
 */
export async function readsTrials({ canvasElement }: Played): Promise<void> {
  const locale = storyLocale();
  const [backlog, progress, review] = [
    bi(locale, 'Backlog', '대기'),
    bi(locale, 'In progress', '진행 중'),
    bi(locale, 'In review', '검토 중'),
  ];
  const tells = (name: string): unknown => expect.stringContaining(name);
  const [minjun, hana] = [bi(locale, 'Minjun Lee', '이민준'), bi(locale, 'Hana Kim', '김하나')];
  // What was said of the card before stays until the answer about this one is there.
  const isSaid = (said: readonly unknown[]): Promise<void> =>
    waitFor(() => expect(saidOfTrial()).toEqual(said), { timeout: SCREEN_TIMEOUT });
  const toggleFirst = async (): Promise<void> => {
    await clickTrigger(document, byId('automation-back'));
    await clickTrigger(document, byId('automation-enabled'));
    await clickTrigger(document, `${byId('automation-try')}:enabled`);
  };
  await waitForScreenReady(canvasElement);
  await waitForSelector(document, '[data-effect="commented"]');
  const opened = [`${backlog} → ${progress}`, tells(minjun), `${progress} → ${review}`];
  await isSaid(opened);
  await tryOn(STORY_CARD_IDS.releaseChecklist);
  await isSaid([tells(hana), `${progress} → ${review}`]);
  await toggleFirst();
  await tryOn(STORY_CARD_IDS.searchIndex);
  await isSaid([`${backlog} → ${review}`]);
  await toggleFirst();
  reveal(await tryOn(STORY_CARD_IDS.searchIndex));
  await isSaid(opened);
  await waitForSelector(document, '[data-verdict="disabled"]');
}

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

/**
 * Opens the timeline over the entry as soon as the pane has no room for it beside, now or once it
 * is narrowed. From then on the journal keeps it open, or closed by who closed it.
 */
function openOnceNarrow(root: HTMLElement, signal: AbortSignal): void {
  const open = (): void => {
    const button = root.querySelector<HTMLElement>(byId('journal-open-timeline'));
    if (!button) return;
    drawn.disconnect();
    button.click();
  };
  const drawn = new MutationObserver(open);
  drawn.observe(root, { childList: true, subtree: true });
  signal.addEventListener('abort', () => {
    drawn.disconnect();
  });
  open();
}

/** The entries of the journal by tag, reference and seal: over the entry in a narrow pane. */
export const openTimeline: Opener = async (root, signal) => {
  await waitForSelector(root, byId('journal-screen'), signal);
  openOnceNarrow(root, signal);
  await clickTrigger(root, byId('journal-filter-sealed'), signal);
  await clickTrigger(root, byId('journal-reference-filter'), signal);
};

/**
 * What may be added to an entry. Opened from the entry itself, whose button stays where it is as
 * the pane narrows: the timeline's is another then, and its dialog goes with it.
 */
export const openTemplates: Opener = async (root, signal) => {
  await clickTrigger(
    root,
    `${byId('journal-entry-view')} ${byId('journal-template-open')}`,
    signal,
  );
  await waitForSelector(document, byId('journal-template'), signal);
};

/** Fills in what the form asks for but its consent, which is given last. */
export const fillForm: Opener = async (root, signal) => {
  const locale = storyLocale();
  const summary = bi(locale, 'Show the plan on the lock screen', '잠금 화면에서 계획 보기');
  await typeInto(root, byId('intake-title'), summary, signal);
  await choose(root, `${byId('intake-field')}[data-property="priority"] select`, 'p1', signal);
};

/** A guest in London takes a time of a host in Seoul. */
export const takeSlotFromLondon: Opener = async (root, signal) => {
  await choose(root, byId('booking-zone'), 'Europe/London', signal);
  await waitForSelector(root, byId('booking-slot-host-start'), signal);
  await clickTrigger(root, byId('booking-slot'), signal);
  await bringToView(root, 'booking-slot-host', signal);
};

/** How long the document of the studio is meant to be: a page of A4. */
export function keepLengthGoal(): () => void {
  const place = {
    userId: STORY_READER_ID,
    containerId: STORY_WIKI_ID,
    fileId: STORY_STUDIO_FILE_ID,
  };
  keepBudget(place, { unit: 'chars', target: CHARACTERS_A_PAGE });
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

/** What is overdue and what is due, with how much of it there is at the speed kept. */
export async function readsPacedDay(played: Played): Promise<void> {
  await shows(
    [
      'today-hub-page',
      'learning-today-view',
      'learning-overdue-section',
      'learning-today-section',
      '[data-testid="learning-overdue-section"] [data-testid="learning-item-position"]',
    ],
    ['learning-today-skeleton'],
  )(played);
  const amounts = await waitForSelector(played.canvasElement, byId('learning-pace-amounts'));
  await expect(amounts).toHaveTextContent('1.4x');
}

/**
 * The page with what it takes to read it, and its headings: beside it, or with the contents where
 * there is no room, which a phone keeps in a drawer.
 */
export async function readsSite(played: Played): Promise<void> {
  await shows(['public-site', 'site-title', 'site-article', 'site-page-title', 'site-reading'])(
    played,
  );
  const locale = storyLocale();
  const named = `${byId('site-contents-outline')}, .site-outline`;
  await waitForSelector(played.canvasElement, named);
  const outlines = [...played.canvasElement.querySelectorAll<HTMLElement>(named)];
  for (const outline of outlines) {
    const headings = [...outline.querySelectorAll('li')].map((line) => line.textContent.trim());
    await expect(headings).toEqual([
      bi(locale, 'Workspace Philosophy', '워크스페이스 설계 원칙'),
      bi(locale, 'Viewport Breakpoints', '뷰포트 분기점'),
      bi(locale, 'Release Checklist', '출시 점검 목록'),
    ]);
  }
  const roomy = matchMedia('(min-width: 1024px)').matches;
  await expect(outlines.filter((outline) => outline.checkVisibility()).length).toBe(roomy ? 1 : 0);
}
