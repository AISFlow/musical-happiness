/**
 * Live end-to-end verification of Wave 29O collaborative review against real PG18 + fvoci-server:
 * 1. Anchored inline text-range comment threads (create via SelectionBubbleBar, reply, author edit,
 *    resolve, reopen, reload persistence, and comment-only permissions without edit rights).
 * 2. Suggest Edits mode (`편집 | 제안`, tracked insertions/deletions over Yjs, anchored popover
 *    Accept/Reject, bulk Accept/Reject, reload persistence).
 * 3. Board card body review + 4-viewport responsive audit (390x844 sheet + 44px tap targets +
 *    inert body, 1280x800 drawer + Escape, 1920x1080 & 2560x1440 docked margin rail).
 */
import { expect, test, type APIRequestContext, type Browser, type Page } from '@playwright/test';

import type { DocNode } from '../src/lib/editor/schema-rules.ts';

import {
  boardPath,
  makeBoard,
  person,
  register,
  type Schemas,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US' });

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

/** Whether `value` is a node of a body as far as `marked` reads one: its marks, its text, what it holds. */
function isNode(value: unknown): value is DocNode {
  if (!isRecord(value) || typeof value.type !== 'string') return false;
  const { marks = [], text = '', content = [] } = value;
  return (
    typeof text === 'string' &&
    Array.isArray(marks) &&
    marks.every((mark) => isRecord(mark) && typeof mark.type === 'string') &&
    Array.isArray(content) &&
    content.every(isNode)
  );
}

/** The text under each mark of `node` and of what it holds, by the mark's name. */
function marked(node: DocNode, found: Record<string, string> = {}): Record<string, string> {
  for (const { type } of node.marks ?? []) found[type] = (found[type] ?? '') + (node.text ?? '');
  for (const child of node.content ?? []) marked(child, found);
  return found;
}

const paragraph = (text: string): object => ({
  type: 'doc',
  content: [{ type: 'paragraph', content: [{ type: 'text', text }] }],
});

/** Selects a substring inside the ProseMirror paragraph with a real pointer drag. */
async function selectTextInBody(page: Page, target: string): Promise<void> {
  const coords = await page.evaluate((needle) => {
    const root = document.querySelector(
      '[data-testid="page-body"] .ProseMirror, [data-testid="card-body"] .ProseMirror',
    );
    if (!root) return null;
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    let node = walker.nextNode();
    while (node) {
      const value = node.nodeValue ?? '';
      const idx = value.indexOf(needle);
      if (idx !== -1) {
        const range = document.createRange();
        range.setStart(node, idx);
        range.setEnd(node, idx + needle.length);
        const rect = range.getBoundingClientRect();
        if (rect.width <= 0 || rect.height <= 0) return null;
        return {
          startX: rect.left + 2,
          endX: rect.right - 2,
          y: rect.top + rect.height / 2,
        };
      }
      node = walker.nextNode();
    }
    return null;
  }, target);
  expect(coords).not.toBeNull();
  if (!coords) return;
  await page.mouse.move(coords.startX, coords.y);
  await page.mouse.down();
  await page.mouse.move(coords.endX, coords.y, { steps: 6 });
  await page.mouse.up();
}

async function setupWikiWithColleague(
  browser: Browser,
  base: string,
  prefix: string,
  bodyText: string,
  colleagueRole?: 'commenter' | 'editor',
) {
  const owner = person(`${prefix}-owner`);
  await register(base, owner);
  const api = await signedIn(base, owner);
  const board = await makeBoard(api, { title: `${prefix}-Board` });
  const inWs = `/api/v1/w/${board.workspaceId}`;
  const wiki = (await (
    await api.post(`${inWs}/wikis`, { data: { title: `${prefix}-Wiki`, visibility: 'private' } })
  ).json()) as Schemas['Container'];

  let colleague: ReturnType<typeof person> | undefined;
  if (colleagueRole) {
    colleague = person(`${prefix}-${colleagueRole}`);
    await register(base, colleague);
    const [found] = (await (
      await api.get(`${inWs}/users`, { params: { search: colleague.username } })
    ).json()) as Schemas['User'][];
    if (!found) throw new Error('expected colleague user');
    await api.post(`${inWs}/containers/${wiki.id}/members`, {
      data: { userId: found.id, role: colleagueRole },
    });
  }

  const pages = `${inWs}/wikis/${wiki.id}/pages`;
  const created = (await (
    await api.post(pages, { data: { title: 'Review Spec' } })
  ).json()) as Schemas['Page'];
  await api.patch(`${pages}/${created.id}`, {
    data: { body: paragraph(bodyText), readAt: created.updatedAt },
  });

  const pageUrl = `/w/${board.workspaceId}/wikis/${wiki.id}/${created.id}`;
  const openPage = async (
    who: ReturnType<typeof person>,
    role: 'editor' | 'commenter',
    viewport: { width: number; height: number },
  ) => {
    const ctx = await browser.newContext({ locale: 'en-US', viewport });
    const p = await ctx.newPage();
    await p.goto(pageUrl);
    await signInOnPage(p, who);
    await expect(p.getByTestId('page-body')).toHaveAttribute(
      'data-editor',
      role === 'editor' ? 'ready' : 'reading',
    );
    await expect(p.getByTestId('inline-review-bar')).toBeVisible();
    return p;
  };

  /** What is under each mark of the page's body, in one reading of it as the server holds it. */
  const stored = async (): Promise<Record<string, string>> => {
    const answer = await api.get(`${pages}/${created.id}`);
    if (!answer.ok()) throw new Error(`the page read: ${answer.status()} ${await answer.text()}`);
    const read: unknown = await answer.json();
    // A page never written has no body: nothing is marked in it.
    const body = isRecord(read) ? (read.body ?? { type: 'doc' }) : undefined;
    if (!isNode(body)) throw new Error('the page read has no body to look for marks in');
    return marked(body);
  };

  return { api, board, owner, colleague, pageUrl, openPage, stored };
}

async function createBoardCard(
  api: APIRequestContext,
  board: { workspaceId: string; boardId: string },
  title: string,
  bodyText: string,
): Promise<string> {
  const inWs = `/api/v1/w/${board.workspaceId}`;
  const card = (await (
    await api.post(`${inWs}/boards/${board.boardId}/cards`, { data: { title } })
  ).json()) as Schemas['Block'];
  await api.patch(`${inWs}/boards/${board.boardId}/cards/${card.id}`, {
    data: { body: paragraph(bodyText) },
  });
  return card.id;
}

test('inline comment threads: owner + comment-only colleague, resolve/reopen, reload', async ({
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const { api, owner, colleague, openPage } = await setupWikiWithColleague(
    browser,
    base,
    'ir-threads',
    'Verify the key assumption before launch and confirm rollout safety.',
    'commenter',
  );
  if (!colleague) throw new Error('expected commenter');
  const ownerPage = await openPage(owner, 'editor', { width: 1920, height: 1080 });
  const commenterPage = await openPage(colleague, 'commenter', { width: 1920, height: 1080 });
  const watched = [watchErrors(ownerPage), watchErrors(commenterPage)];

  // 1. Owner selects prose -> clicks Comment in SelectionBubbleBar -> submits anchored thread.
  await selectTextInBody(ownerPage, 'key assumption');
  await expect(ownerPage.getByTestId('bubble-inline-comment')).toBeVisible();
  await ownerPage.getByTestId('bubble-inline-comment').click();
  await expect(ownerPage.getByTestId('inline-comments-rail')).toHaveAttribute(
    'data-presentation',
    'docked',
  );
  await ownerPage.getByTestId('inline-comment-composer-input').fill('Please link benchmark data');
  await ownerPage.getByTestId('inline-comment-composer-submit').click();

  await expect(ownerPage.getByTestId('inline-thread-card')).toHaveCount(1);
  await expect(ownerPage.getByTestId('inline-thread-quote').first()).toContainText(
    'key assumption',
  );
  await expect(
    ownerPage.locator('[data-testid="page-body"] span[data-inline-comment-thread]'),
  ).toHaveCount(1);

  // 2. Comment-only colleague sees NO Suggest Edits toggle, reloads threads, replies, edits reply,
  //    and leaves a brand-new inline comment thread by selecting prose in the read-only body.
  await expect(commenterPage.getByTestId('review-mode-suggest')).toHaveCount(0);
  await commenterPage.reload();
  await expect(commenterPage.getByTestId('page-body')).toHaveAttribute('data-editor', 'reading');
  await expect(commenterPage.getByTestId('inline-thread-card')).toHaveCount(1);

  const firstCard = commenterPage.getByTestId('inline-thread-card').first();
  await firstCard.getByTestId('inline-thread-reply-input').fill('Benchmark table added');
  await firstCard.getByTestId('inline-thread-reply-submit').click();
  await expect(firstCard.getByTestId('inline-thread-message')).toHaveCount(2);

  await firstCard.getByTestId('inline-message-edit').click();
  await firstCard.getByTestId('inline-message-edit-input').fill('Verified benchmark table added');
  await firstCard.getByTestId('inline-message-edit-save').click();
  await expect(firstCard).toContainText('Verified benchmark table added');

  await selectTextInBody(commenterPage, 'rollout safety');
  await expect(commenterPage.getByTestId('bubble-inline-comment')).toBeVisible();
  await commenterPage.getByTestId('bubble-inline-comment').click();
  await commenterPage
    .getByTestId('inline-comment-composer-input')
    .fill('Add canary rollback checklist');
  await commenterPage.getByTestId('inline-comment-composer-submit').click();
  await expect(commenterPage.getByTestId('inline-thread-card')).toHaveCount(2);
  // The commenter writes nothing into the body: the server marks the text, the room brings it.
  await expect(
    commenterPage.locator('[data-testid="page-body"] span[data-inline-comment-thread]'),
  ).toHaveCount(2);
  await expect(commenterPage.getByTestId('inline-review-error')).toHaveCount(0);

  // 3. Owner resolves the first thread -> moves to Resolved tab -> reopens -> persists on reload.
  await ownerPage.reload();
  await expect(ownerPage.getByTestId('inline-thread-card')).toHaveCount(2);
  await expect(
    ownerPage.locator('[data-testid="page-body"] span[data-inline-comment-thread]'),
  ).toHaveCount(2);
  await ownerPage
    .getByTestId('inline-thread-card')
    .first()
    .getByTestId('inline-thread-resolve')
    .click();
  await expect(ownerPage.getByTestId('inline-thread-card')).toHaveCount(1);
  await expect(
    ownerPage.locator('[data-testid="page-body"] span[data-inline-comment-thread][data-resolved]'),
  ).toHaveCount(1);

  await ownerPage.getByTestId('inline-review-tab-resolved').click();
  await expect(ownerPage.getByTestId('inline-thread-card')).toHaveCount(1);
  await ownerPage.getByTestId('inline-thread-reopen').click();
  await ownerPage.getByTestId('inline-review-tab-open').click();
  await expect(ownerPage.getByTestId('inline-thread-card')).toHaveCount(2);

  for (const errors of watched) expect(errors).toEqual([]);
  await ownerPage.context().close();
  await commenterPage.context().close();
  await api.dispose();
});

test('Suggest Edits mode: tracked inserts/deletes, popover Accept/Reject, bulk actions & reload', async ({
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const { api, owner, openPage, stored } = await setupWikiWithColleague(
    browser,
    base,
    'ir-suggest',
    'Alpha draft clause.',
  );
  const page = await openPage(owner, 'editor', { width: 1920, height: 1080 });
  const errors = watchErrors(page);

  await page.getByTestId('review-mode-suggest').click();
  await expect(page.getByTestId('review-mode-suggest')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('review-mode-suggest-hint')).toBeVisible();

  // Type a tracked insertion inside the paragraph.
  const prose = page.locator('[data-testid="page-body"] .ProseMirror');
  await prose.click();
  await page.keyboard.press('End');
  await page.keyboard.type(' Revised');

  const insMark = prose.locator('ins[data-suggestion-insert]');
  await expect(insMark).toHaveCount(1);
  await expect(insMark).toContainText('Revised');

  // Click suggestion mark -> anchored popover opens -> Accept unwraps the insertion.
  await insMark.click();
  await expect(page.getByTestId('suggestion-popover')).toBeVisible();
  await page.getByTestId('suggestion-accept-btn').click();
  await expect(insMark).toHaveCount(0);
  await expect(prose).toContainText('Alpha draft clause. Revised');

  // Make a tracked deletion + insertion -> verify Yjs persistence across reload -> bulk Reject.
  await prose.click();
  await page.keyboard.press('End');
  await page.keyboard.press('Backspace');
  await page.keyboard.type('!');
  await expect(prose.locator('del[data-suggestion-delete]')).toHaveCount(1);
  await expect(prose.locator('ins[data-suggestion-insert]')).toHaveCount(1);

  // The server holds both tracked changes in one reading of the page (the room's document,
  // written to it), each on its own letter; a reload, which reads them from there, shows them.
  const tracked = { suggestionDelete: 'd', suggestionInsert: '!' };
  await expect.poll(stored, { timeout: 20_000 }).toEqual(tracked);
  await page.reload();
  await expect(page.getByTestId('page-body')).toHaveAttribute('data-editor', 'ready');
  await expect(prose.locator('del[data-suggestion-delete]')).toHaveText(tracked.suggestionDelete);
  await expect(prose.locator('ins[data-suggestion-insert]')).toHaveText(tracked.suggestionInsert);

  // Switch to Suggestions tab and click Reject all -> reverts cleanly.
  await page.getByTestId('inline-review-tab-suggestions').click();
  await expect(page.getByTestId('suggestions-bulk-actions')).toBeVisible();
  await page.getByTestId('suggestions-reject-all').click();
  await expect(prose.locator('del[data-suggestion-delete]')).toHaveCount(0);
  await expect(prose.locator('ins[data-suggestion-insert]')).toHaveCount(0);
  await expect(prose).toContainText('Alpha draft clause. Revised');

  expect(errors).toEqual([]);
  await page.context().close();
  await api.dispose();
});

test('responsive 4-viewport audit (390, 1280, 1920, 2560) and Board card review', async ({
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const { api, board, owner, openPage } = await setupWikiWithColleague(
    browser,
    base,
    'ir-viewports',
    'Responsive layout check across desktop, laptop, and compact phone viewports.',
  );

  // Create one thread first so docked mode renders on wide viewports.
  const page = await openPage(owner, 'editor', { width: 2560, height: 1440 });
  const errors = watchErrors(page);

  await selectTextInBody(page, 'Responsive layout');
  await page.getByTestId('bubble-inline-comment').click();
  await page.getByTestId('inline-comment-composer-input').fill('Viewport check');
  await page.getByTestId('inline-comment-composer-submit').click();
  await expect(page.getByTestId('inline-thread-card')).toHaveCount(1);

  // 1. 2560x1440 & 1920x1080 -> docked persistent right-margin rail, zero horizontal overflow.
  for (const vp of [
    { width: 2560, height: 1440 },
    { width: 1920, height: 1080 },
  ]) {
    await page.setViewportSize(vp);
    await expect(page.getByTestId('inline-comments-rail')).toHaveAttribute(
      'data-presentation',
      'docked',
    );
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth > document.documentElement.clientWidth,
    );
    expect(overflow).toBe(false);
  }
  // The toggle closes the docked rail though it has a thread, and opens it again.
  await page.getByTestId('inline-review-toggle').click();
  await expect(page.getByTestId('inline-comments-rail')).toHaveCount(0);
  await expect(page.getByTestId('inline-review-toggle')).toHaveAttribute('aria-expanded', 'false');
  await page.getByTestId('inline-review-toggle').click();
  await expect(page.getByTestId('inline-comments-rail')).toHaveAttribute(
    'data-presentation',
    'docked',
  );

  // 2. 1280x800 -> toggleable drawer, Escape closes and restores focus to toggle button.
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(page.getByTestId('inline-comments-rail')).toHaveAttribute(
    'data-presentation',
    'drawer',
  );
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('inline-comments-rail')).toHaveCount(0);
  await expect(page.getByTestId('inline-review-toggle')).toBeFocused();
  const laptopOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth > document.documentElement.clientWidth,
  );
  expect(laptopOverflow).toBe(false);

  // 3. 390x844 iPhone -> bottom sheet with >= 44px tap targets & Escape close, zero overflow.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByTestId('inline-review-toggle').click();
  const rail = page.getByTestId('inline-comments-rail');
  await expect(rail).toHaveAttribute('data-presentation', 'sheet');
  const closeBox = await page.getByTestId('inline-review-close').boundingBox();
  const tabBox = await page.getByTestId('inline-review-tab-open').boundingBox();
  expect(closeBox?.height ?? 0).toBeGreaterThanOrEqual(44);
  expect(tabBox?.height ?? 0).toBeGreaterThanOrEqual(44);
  const mobileOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth > document.documentElement.clientWidth,
  );
  expect(mobileOverflow).toBe(false);
  await page.keyboard.press('Escape');
  await expect(rail).toHaveCount(0);

  // 4. Board card body supports Suggest Edits & drawer rail cleanly.
  const cardId = await createBoardCard(api, board, 'Review Card', 'Board card review text.');
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(boardPath(board, board.viewId, cardId));
  await expect(page.getByTestId('card-body')).toHaveAttribute('data-editor', 'ready');
  await expect(page.getByTestId('inline-review-bar')).toBeVisible();
  await expect(page.getByTestId('review-mode-suggest')).toBeVisible();
  await page.getByTestId('inline-review-toggle').click();
  await expect(page.getByTestId('inline-comments-rail')).toHaveAttribute(
    'data-presentation',
    'drawer',
  );

  expect(errors).toEqual([]);
  await page.context().close();
  await api.dispose();
});
