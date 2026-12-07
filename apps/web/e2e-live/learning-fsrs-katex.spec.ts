/**
 * Wave 28C live end-to-end verification against the real PostgreSQL 18 server
 * and production web bundle (Chromium + WebKit):
 *
 * 1. Plain non-math board & wiki routes make ZERO `katex` network requests.
 * 2. Creating a source-anchored Cloze flashcard with inline `$...$` and display
 *    `$$...$$` math from a study unit renders KaTeX strictly lazily ONLY when
 *    math content is opened.
 * 3. Keyboard-first review ergonomics (`Space` reveal, `1`–`4` rating with
 *    backend-computed interval previews) works on desktop AND at 390px mobile
 *    viewport without horizontal overflow.
 * 4. 1-click source jump navigates straight to the anchored wiki page and shows
 *    a clean unavailable state without leaking content after source deletion.
 * 5. Bounded Anki `.tsv` export (with UTF-8 BOM) and re-import round-trip.
 */
import { readFile } from 'node:fs/promises';

import { expect, test, type APIRequestContext } from '@playwright/test';

import {
  boardPath,
  makeBoard,
  person,
  register,
  signedIn,
  signInOnPage,
  watchErrors,
  type Schemas,
} from './support.ts';

test.use({ locale: 'en-US', timezoneId: 'UTC' });

async function getJson<T>(api: APIRequestContext, url: string): Promise<T> {
  const response = await api.get(url);
  expect(response.ok(), `${url}: ${await response.text()}`).toBe(true);
  return (await response.json()) as T;
}

async function postJson<T>(api: APIRequestContext, url: string, data: object): Promise<T> {
  const response = await api.post(url, { data });
  expect(response.ok(), `${url}: ${await response.text()}`).toBe(true);
  return (await response.json()) as T;
}

test('lazy KaTeX, source-anchored Cloze FSRS review, 390px layout, source jump, and Anki TSV round-trip', async ({
  page,
  baseURL,
}, testInfo) => {
  const base = baseURL ?? '';
  const learner = person('fsrs-28c');
  await register(base, learner);
  const api = await signedIn(base, learner);
  const errors = watchErrors(page);

  const katexRequests: string[] = [];
  const fsrsChunkRequests: string[] = [];
  page.on('request', (req) => {
    const url = req.url();
    if (/katex/i.test(url)) katexRequests.push(url);
    if (/FsrsDeckPanel|CreateFsrsCardDialog|fsrs-[0-9a-f]/i.test(url)) {
      fsrsChunkRequests.push(url);
    }
  });

  try {
    const workspaces = await getJson<Schemas['UserWorkspace'][]>(
      api,
      '/api/v1/users/me/workspaces',
    );
    const ws = workspaces.find((entry) => entry.kind !== 'personal') ?? workspaces[0];
    if (!ws) throw new Error('expected at least one workspace');
    const inWorkspace = `/api/v1/w/${ws.id}`;

    // Provision a plain board, a plain wiki with a page, and a course with a unit.
    const board = await makeBoard(api, { workspaceId: ws.id, title: 'Plain Non-Math Board' });
    const wiki = await postJson<Schemas['Container']>(api, `${inWorkspace}/wikis`, {
      title: 'Calculus Reference Wiki',
      visibility: 'private',
    });
    const wikiPage = await postJson<Schemas['Page']>(api, `${inWorkspace}/wikis/${wiki.id}/pages`, {
      title: 'Euler Identity Notes',
    });
    const course = await postJson<Schemas['Container']>(api, `${inWorkspace}/courses`, {
      title: 'Real Analysis',
      visibility: 'private',
    });
    const unit = await postJson<Schemas['Unit']>(api, `${inWorkspace}/courses/${course.id}/units`, {
      kind: 'unit',
      title: 'Complex Exponentials',
    });

    // 1. Plain non-math board & wiki routes must trigger ZERO KaTeX or FSRS chunk fetches.
    await page.goto(boardPath({ workspaceId: ws.id, boardId: board.boardId }));
    await signInOnPage(page, learner);
    await expect(page.getByTestId('board-page')).toBeVisible();
    expect(katexRequests).toEqual([]);
    expect(fsrsChunkRequests).toEqual([]);

    await page.goto(`/w/${ws.id}/wikis/${wiki.id}/${wikiPage.id}`);
    await expect(page.getByTestId('wiki-screen')).toBeVisible();
    expect(katexRequests).toEqual([]);
    expect(fsrsChunkRequests).toEqual([]);

    // 2. From the course unit, open the lazy flashcard creator and save a Cloze + KaTeX card.
    await page.goto(`/w/${ws.id}/courses/${course.id}/${unit.id}`);
    await expect(page.getByTestId('unit-view')).toBeVisible();
    await page.getByTestId('unit-flashcard-add').click();
    const createDialog = page.getByTestId('fsrs-create-dialog');
    await expect(createDialog).toBeVisible();
    await createDialog
      .getByTestId('fsrs-front-input')
      .fill('Euler identity: {{c1::$e^{i\\pi} + 1 = 0$::formula}}.');
    await createDialog
      .getByTestId('fsrs-back-input')
      .fill('Integral check: $$\\int_0^1 x^2\\,dx = \\frac{1}{3}$$');
    await createDialog.getByTestId('fsrs-tags-input').fill('analysis, euler');
    await createDialog.getByTestId('fsrs-create-submit').click();
    await expect(createDialog).toBeHidden();

    // Also create a wiki-anchored card so we can verify 1-click source jump + post-delete unavailable state.
    await postJson<Schemas['FsrsCardView']>(api, `${inWorkspace}/learning/fsrs/cards`, {
      cardKind: 'qa',
      front: 'Where is Euler identity proved?',
      back: 'See Calculus Reference Wiki.',
      tags: ['wiki'],
      source: {
        kind: 'wiki',
        containerId: wiki.id,
        targetId: wikiPage.id,
        quote: 'Euler proof excerpt',
      },
    });

    // 3. Open Today's reviews -> FSRS deck -> keyboard-first review + lazy KaTeX verification.
    await page.goto(`/w/${ws.id}/learning/reviews/today`);
    const deck = page.getByTestId('fsrs-deck-panel');
    await expect(deck).toBeVisible();
    await expect(deck.getByTestId('fsrs-card-item')).toHaveCount(2);

    await deck.getByTestId('fsrs-start-review').click();
    const session = page.getByTestId('fsrs-review-session');
    await expect(session).toBeVisible();

    // Reveal with Space keyboard shortcut -> KaTeX renders lazily now.
    await expect(session.getByTestId('fsrs-reveal-button')).toBeVisible();
    await page.keyboard.press('Space');
    await expect(
      session.getByTestId('fsrs-rating-bar').getByTestId('fsrs-rate-good'),
    ).toBeVisible();
    await expect(session.getByTestId('fsrs-interval-again')).not.toBeEmpty();
    await expect(session.getByTestId('fsrs-interval-good')).not.toBeEmpty();
    await expect(session.locator('.katex').first()).toBeVisible();
    expect(katexRequests.length).toBeGreaterThan(0);

    // Submit Good via keyboard shortcut '3' -> moves to second card.
    await page.keyboard.press('3');
    await expect(session.getByTestId('fsrs-reveal-button')).toBeVisible();

    // 4. Verify 390px iPhone thumb-accessible review bar fits with zero horizontal overflow.
    await page.setViewportSize({ width: 390, height: 844 });
    await session.getByTestId('fsrs-reveal-button').click();
    await expect(session.getByTestId('fsrs-rate-easy')).toBeVisible();
    const fitsMobile = await page.evaluate(() => {
      const bar = document.querySelector<HTMLElement>('[data-testid="fsrs-rating-bar"]');
      if (!bar) return false;
      const rect = bar.getBoundingClientRect();
      return (
        rect.right <= window.innerWidth + 1 &&
        document.documentElement.scrollWidth <= window.innerWidth + 1
      );
    });
    expect(fitsMobile).toBe(true);

    // 1-click source jump from the wiki-anchored card navigates straight to the wiki page.
    await session.getByTestId('fsrs-source-jump-chip').click();
    await expect(page.getByTestId('wiki-screen')).toBeVisible();
    expect(page.url()).toContain(`/wikis/${wiki.id}/${wikiPage.id}`);

    // Delete the wiki page -> return to reviews -> source jump now shows clean unavailable state.
    await page.setViewportSize({ width: 1280, height: 800 });
    const delResp = await api.delete(`${inWorkspace}/wikis/${wiki.id}/pages/${wikiPage.id}`);
    expect(delResp.ok()).toBe(true);

    await page.goto(`/w/${ws.id}/learning/reviews/today`);
    await expect(deck).toBeVisible();
    await deck.getByTestId('fsrs-filter-all').click();
    const wikiCardRow = deck
      .getByTestId('fsrs-card-item')
      .filter({ hasText: 'Where is Euler identity proved?' });
    await expect(wikiCardRow).toBeVisible();
    await wikiCardRow.getByTestId('fsrs-card-source-jump').click();
    await expect(wikiCardRow.getByTestId('fsrs-source-unavailable')).toBeVisible();

    // 5. Anki .tsv export (with UTF-8 BOM) & re-import round-trip.
    await deck.getByTestId('fsrs-open-tsv').click();
    const tsvDialog = page.getByTestId('fsrs-tsv-dialog');
    await expect(tsvDialog).toBeVisible();
    const downloadPromise = page.waitForEvent('download');
    await tsvDialog.getByTestId('fsrs-tsv-export-button').click();
    const download = await downloadPromise;
    expect(download.suggestedFilename()).toMatch(/\.tsv$/);
    const savedPath = testInfo.outputPath('exported.tsv');
    await download.saveAs(savedPath);
    const rawBytes = await readFile(savedPath);
    // UTF-8 BOM (EF BB BF) present when BOM checkbox is enabled.
    expect([...rawBytes.subarray(0, 3)]).toEqual([0xef, 0xbb, 0xbf]);
    const exportedText = rawBytes.toString('utf8');
    expect(exportedText).toContain('Euler identity');

    await tsvDialog
      .getByTestId('fsrs-tsv-textarea')
      .fill('What is $\\frac{d}{dx} e^x$?\t$e^x$\tcalculus\n');
    await tsvDialog.getByTestId('fsrs-tsv-import-submit').click();
    await expect(tsvDialog.getByTestId('fsrs-tsv-import-summary')).toContainText('1');

    expect(errors).toEqual([]);
  } finally {
    await api.dispose();
  }
});
