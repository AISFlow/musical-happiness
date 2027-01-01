/**
 * Wave 29K on the real server, at a phone's width and three desktop ones:
 * a page shows another's part below a heading (`![[Plan#Steps]]`), says
 * alike of what the reader may not see, and tells a page that shows itself as
 * a cycle; a reference previews what it names; the local graph of the page
 * goes one link out or two; a page opens beside with Ctrl/Cmd+click, both
 * edited, swapped (both edited again) and closed; and the body goes to its
 * Markdown and back keeping its references, transclusions, math and callouts,
 * what was left unsaved going into its own page when another is opened. What
 * the reader may not see (their own diary's entry, a colleague's private
 * wiki) is shown, previewed and graphed as nothing.
 */
import { expect, test, type Browser, type Page, type Request } from '@playwright/test';

import { untilRead } from '../e2e/shell.support.ts';

import {
  makeBoard,
  person,
  register,
  type Schemas,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US' });

const NOBODY = '00000000-0000-4000-8000-000000000000';

const text = (value: string) => ({ type: 'text', text: value });
const paragraph = (...content: object[]) => ({ type: 'paragraph', content });
const heading = (level: number, value: string) => ({
  type: 'heading',
  attrs: { level },
  content: [text(value)],
});

const reference = (id: string) => ({ type: 'reference', attrs: { id } });
const transclusion = (id: string, heading?: string) => ({
  type: 'transclusion',
  attrs: heading === undefined ? { id } : { id, heading },
});

/** Journal's body: it names Plan, shows Plan's steps and what nobody may see, and holds math in a callout. */
const journalBlocks = (planId: string, lead = 'Today see '): object[] => [
  paragraph(text(lead), reference(planId), text('.')),
  transclusion(planId, 'Steps'),
  transclusion(NOBODY),
  {
    type: 'callout',
    attrs: { tone: 'info' },
    content: [paragraph(text('Mind '), { type: 'inlineMath', attrs: { latex: 'x^2' } })],
  },
];

interface Wiki {
  workspaceId: string;
  address: (pageId: string) => string;
  pages: Record<'plan' | 'journal' | 'loop', string>;
  stored: (pageId: string) => Promise<string>;
  /** Makes another page of the wiki with this body, and gives its identifier. */
  add: (title: string, content: object[]) => Promise<string>;
}

/** A wiki of three pages: Plan, Journal (naming and showing Plan), and Loop (showing itself). */
async function wikiOf(base: string, owner: ReturnType<typeof person>): Promise<Wiki> {
  const api = await signedIn(base, owner);
  const { workspaceId } = await makeBoard(api, { title: 'Desk' });
  const at = `/api/v1/w/${workspaceId}`;
  const wiki = (await (
    await api.post(`${at}/wikis`, { data: { title: 'Notes', visibility: 'private' } })
  ).json()) as Schemas['Container'];
  const made = async (title: string) =>
    (await (
      await api.post(`${at}/wikis/${wiki.id}/pages`, { data: { title } })
    ).json()) as Schemas['Page'];
  const [plan, journal, loop] = [await made('Plan'), await made('Journal'), await made('Loop')];
  const write = async (page: Schemas['Page'], content: object[]) => {
    const answer = await api.patch(`${at}/wikis/${wiki.id}/pages/${page.id}`, {
      data: { readAt: page.updatedAt, body: { type: 'doc', content } },
    });
    expect(answer.ok(), await answer.text()).toBe(true);
  };
  await write(plan, [
    heading(2, 'Steps'),
    paragraph(text('Mix the buffer first.')),
    heading(2, 'Risks'),
    paragraph(text('Spills are hidden here.')),
  ]);
  await write(journal, journalBlocks(plan.id));
  await write(loop, [transclusion(loop.id)]);
  return {
    workspaceId,
    add: async (title, content) => {
      const page = await made(title);
      await write(page, content);
      return page.id;
    },
    address: (pageId) => `/w/${workspaceId}/wikis/${wiki.id}/${pageId}`,
    pages: { plan: plan.id, journal: journal.id, loop: loop.id },
    stored: async (pageId) =>
      JSON.stringify(
        (
          (await (
            await api.get(`${at}/wikis/${wiki.id}/pages/${pageId}`)
          ).json()) as Schemas['Page']
        ).body,
      ),
  };
}

async function opened(
  browser: Browser,
  address: string,
  who: ReturnType<typeof person>,
  viewport: { width: number; height: number },
  touch = false,
): Promise<Page> {
  const context = await browser.newContext({
    locale: 'en-US',
    viewport,
    reducedMotion: 'reduce',
    ...(touch ? { hasTouch: true, isMobile: true } : {}),
  });
  const page = await context.newPage();
  await page.goto(address);
  await signInOnPage(page, who);
  await expect(page.getByTestId('page-body')).toHaveAttribute('data-editor', 'ready');
  return page;
}

/** Whether the page scrolls sideways: it should not, at any width. */
const overflows = (page: Page): Promise<boolean> =>
  page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth);

async function showsTransclusions(page: Page): Promise<void> {
  const shown = page.getByTestId('page-body').getByTestId('transclusion');
  const part = shown.filter({ has: page.getByTestId('transclusion-heading') });
  await expect(part).toHaveAttribute('data-transclusion-state', 'shown');
  await expect(part.getByTestId('transclusion-heading')).toHaveText('# Steps');
  await expect(part).toContainText('Mix the buffer first.');
  await expect(part).not.toContainText('Spills are hidden here.');
  // What names nothing says what anything unseen says, and no more.
  await expect(
    page.getByTestId('page-body').getByText('An embedded note you cannot see'),
  ).toHaveCount(1);
}

/** Clicks at the start of a body's first line, away from what a transclusion draws. */
const intoBody = (body: ReturnType<Page['getByTestId']>) =>
  body
    .locator('[contenteditable]')
    .first()
    .click({ position: { x: 4, y: 4 } });

/** Swaps Plan, beside, with Journal, shown; types in both, each in its own room; closes. */
async function swapsAndEditsBoth(page: Page, wiki: Wiki): Promise<void> {
  const beside = page.getByTestId('wiki-split-pane');
  await beside.getByTestId('wiki-split-swap').click();
  await expect(page).toHaveURL(new RegExp(`${wiki.pages.plan}$`));
  await expect(beside.getByTestId('wiki-split-title')).toHaveText('Journal');
  const [shown, besideBody] = [
    page.getByTestId('page-body'),
    beside.getByTestId('split-page-body'),
  ];
  await expect(shown).toHaveAttribute('data-editor', 'ready');
  await expect(besideBody).toHaveAttribute('data-editor', 'ready');
  await expect(besideBody.getByTestId('transclusion').first()).toBeVisible();
  await intoBody(shown);
  await page.keyboard.press('ControlOrMeta+End');
  await page.keyboard.type(' Shown after the swap.');
  await intoBody(besideBody);
  await page.keyboard.press('ControlOrMeta+Home');
  await page.keyboard.type('Swapped. ');
  await expect
    .poll(() => wiki.stored(wiki.pages.plan), { timeout: 20_000 })
    .toContain('Shown after the swap.');
  await expect
    .poll(() => wiki.stored(wiki.pages.journal), { timeout: 20_000 })
    .toContain('Swapped. Today see ');
  await beside.getByTestId('wiki-split-close').click();
  await expect(beside).toHaveCount(0);
}

for (const viewport of [
  { width: 1280, height: 800 },
  { width: 1920, height: 1080 },
  { width: 2560, height: 1440 },
]) {
  test(`at ${viewport.width}px: transclusion, preview, local graph, split panes and Markdown source`, async ({
    browser,
    baseURL,
  }) => {
    test.setTimeout(240_000);
    const owner = person(`obs-${viewport.width}`);
    await register(baseURL ?? '', owner);
    const wiki = await wikiOf(baseURL ?? '', owner);
    const page = await opened(browser, wiki.address(wiki.pages.journal), owner, viewport);
    const errors = watchErrors(page);
    await showsTransclusions(page);

    // The preview of a reference: after the pointer rests, gone with Escape.
    const chip = page.getByTestId('page-body').locator('[data-reference]').first();
    await expect(chip).toHaveAttribute('data-state', 'shown');
    await chip.hover();
    const preview = page.getByTestId('reference-preview');
    await expect(preview).toBeVisible();
    await expect(preview).toContainText('Plan');
    await expect(preview).toContainText('Steps');
    await page.keyboard.press('Escape');
    await expect(preview).toBeHidden();

    // The local graph of the page: in sight on a wide screen, behind a tab on a narrower one.
    const tab = page.getByTestId('outline-tab-aside');
    const under = page.getByTestId('page-aside-below');
    if (await tab.isVisible()) await tab.click();
    else if (await under.isVisible()) await under.locator('summary').click();
    const graph = page.getByTestId('local-graph');
    await expect(graph.getByTestId('local-graph-node')).toHaveCount(2);
    await graph.getByTestId('local-graph-depth-2').click();
    await expect(graph.getByTestId('local-graph-depth-2')).toHaveAttribute('aria-pressed', 'true');
    await expect(graph.getByTestId('local-graph-full')).toHaveAttribute('href', /\/graph$/);

    // Ctrl/Cmd+click on the reference opens Plan beside, edited there too.
    await chip.getByRole('link').click({ modifiers: ['ControlOrMeta'] });
    const beside = page.getByTestId('wiki-split-pane');
    await expect(beside.getByTestId('wiki-split-title')).toHaveText('Plan');
    const besideBody = beside.getByTestId('split-page-body');
    await expect(besideBody).toHaveAttribute('data-editor', 'ready');
    if (viewport.width === 1280) {
      const [main, side] = await Promise.all([
        page.locator('#wiki-split-shown').boundingBox(),
        page.locator('#wiki-split-beside').boundingBox(),
      ]);
      expect(Math.abs((main?.width ?? 0) - (side?.width ?? 0))).toBeLessThan(40);
    }
    await besideBody.locator('[contenteditable]').first().click();
    await page.keyboard.press('ControlOrMeta+End');
    await page.keyboard.type(' Written beside.');
    await expect
      .poll(() => wiki.stored(wiki.pages.plan), { timeout: 20_000 })
      .toContain('Written beside.');

    await swapsAndEditsBoth(page, wiki);

    // Back on Journal: its Markdown, edited, and back, keeping what is not text.
    await page.goto(wiki.address(wiki.pages.journal));
    await expect(page.getByTestId('page-body')).toHaveAttribute('data-editor', 'ready');
    await page.getByTestId('page-body').locator('[contenteditable]').first().click();
    await page.keyboard.press('ControlOrMeta+Shift+M');
    const source = page.getByTestId('markdown-source');
    await expect(source).toBeFocused();
    await expect(source).toHaveValue(/Today see \[\[Plan\]\]\./);
    await expect(source).toHaveValue(/!\[\[Plan#Steps\]\]/);
    await expect(source).toHaveValue(/> \[!NOTE\]\n> Mind \$x\^2\$/);
    await source.press('ControlOrMeta+End');
    await source.pressSequentially('\n\nAdded in source.');
    await page.keyboard.press('ControlOrMeta+Shift+M');
    await expect(source).toHaveCount(0);
    await expect
      .poll(() => wiki.stored(wiki.pages.journal), { timeout: 20_000 })
      .toContain('Added in source.');
    // What was not text came back as it was: the body is what it was, and the paragraph written.
    expect(JSON.parse(await wiki.stored(wiki.pages.journal))).toEqual({
      type: 'doc',
      content: [
        ...journalBlocks(wiki.pages.plan, 'Swapped. Today see '),
        paragraph(text('Added in source.')),
      ],
    });

    // A page that shows itself says so, once.
    await page.goto(wiki.address(wiki.pages.loop));
    await expect(
      page.getByTestId('page-body').locator('[data-transclusion-state="cycle"]'),
    ).toHaveCount(1);
    expect(await overflows(page)).toBe(false);
    expect(errors).toEqual([]);
    await page.context().close();
  });
}

test('at a phone’s width: the two pages are tabs, the preview stays away, nothing scrolls sideways', async ({
  browser,
  baseURL,
}) => {
  test.setTimeout(180_000);
  const owner = person('obs-390');
  await register(baseURL ?? '', owner);
  const wiki = await wikiOf(baseURL ?? '', owner);
  const page = await opened(
    browser,
    wiki.address(wiki.pages.journal),
    owner,
    { width: 390, height: 844 },
    true,
  );
  const errors = watchErrors(page);
  await showsTransclusions(page);
  expect(await overflows(page)).toBe(false);

  const chip = page.getByTestId('page-body').locator('[data-reference]').first();
  await chip.getByRole('link').focus();
  await expect(page.getByTestId('reference-preview')).toHaveCount(0);

  // The local graph is below the page, folded until opened.
  await page.getByTestId('page-aside-below').locator('summary').click();
  await expect(page.getByTestId('local-graph').getByTestId('local-graph-node')).toHaveCount(2);
  expect(await overflows(page)).toBe(false);

  await chip.getByRole('link').click({ modifiers: ['ControlOrMeta'] });
  const besideTab = page.getByTestId('wiki-split-tab-beside');
  const shownTab = page.getByTestId('wiki-split-tab-shown');
  await expect(besideTab).toHaveAttribute('aria-selected', 'true');
  await expect(besideTab).toHaveText('Plan');
  for (const tab of [besideTab, shownTab]) {
    expect((await tab.boundingBox())?.height ?? 0).toBeGreaterThanOrEqual(44);
  }
  await expect(page.getByTestId('split-page-body')).toBeVisible();
  await expect(page.getByTestId('page-body')).toBeHidden();
  await shownTab.click();
  await expect(page.getByTestId('page-body')).toBeVisible();
  await expect(page.getByTestId('split-page-body')).toBeHidden();
  expect(await overflows(page)).toBe(false);

  await besideTab.click();
  await page.getByTestId('wiki-split-close').click();
  await expect(besideTab).toHaveCount(0);
  await expect(page.getByTestId('page-body')).toBeVisible();
  expect(errors).toEqual([]);
  await page.context().close();
});

const WIDE = { width: 1920, height: 1080 };

test('Markdown left unsaved goes into its own page when another page is opened from the tree', async ({
  browser,
  baseURL,
}) => {
  test.setTimeout(180_000);
  const owner = person('obs-leave');
  await register(baseURL ?? '', owner);
  const wiki = await wikiOf(baseURL ?? '', owner);
  const page = await opened(browser, wiki.address(wiki.pages.journal), owner, WIDE);
  const errors = watchErrors(page);
  await intoBody(page.getByTestId('page-body'));
  await page.keyboard.press('ControlOrMeta+Shift+M');
  const source = page.getByTestId('markdown-source');
  await expect(source).toBeFocused();
  await source.press('ControlOrMeta+End');
  await source.pressSequentially('\n\nLeft unsaved.');
  const row = (id: string) => page.locator(`[role="treeitem"][data-page="${id}"]`);
  await row(wiki.pages.plan).click();
  await expect(page).toHaveURL(new RegExp(`${wiki.pages.plan}$`));
  await expect(page.getByTestId('page-body')).toHaveAttribute('data-editor', 'ready');
  await expect
    .poll(() => wiki.stored(wiki.pages.journal), { timeout: 20_000 })
    .toContain('Left unsaved.');
  expect(await wiki.stored(wiki.pages.plan)).not.toContain('Left unsaved.');
  expect(JSON.parse(await wiki.stored(wiki.pages.journal))).toEqual({
    type: 'doc',
    content: [...journalBlocks(wiki.pages.plan), paragraph(text('Left unsaved.'))],
  });
  // Back on Journal, it is there, in rich text.
  await row(wiki.pages.journal).click();
  await expect(page.getByTestId('page-body')).toContainText('Left unsaved.');
  await expect(source).toHaveCount(0);
  expect(errors).toEqual([]);
  await page.context().close();
});

test('what the reader may not see, their own diary’s entry or a colleague’s private page, is shown, previewed and graphed as nothing', async ({
  browser,
  baseURL,
}) => {
  test.setTimeout(180_000);
  const base = baseURL ?? '';
  const [owner, colleague] = [person('obs-owner'), person('obs-colleague')];
  for (const who of [owner, colleague]) await register(base, who);
  const wiki = await wikiOf(base, owner);
  // The owner's own diary, in their own space: read by them, and by nothing of a workspace.
  const mine = await signedIn(base, owner);
  const spaces = (await (
    await mine.get('/api/v1/users/me/workspaces')
  ).json()) as Schemas['UserWorkspace'][];
  const own = spaces.find((space) => space.kind === 'personal')?.id ?? '';
  const diary = (await (
    await mine.post(`/api/v1/w/${own}/diaries`, { data: { ifNone: true } })
  ).json()) as Schemas['Container'];
  const entry = (await (
    await mine.post(`/api/v1/w/${own}/diaries/${diary.id}/entries`, {
      data: { date: '2026-12-01' },
    })
  ).json()) as Schemas['DiaryEntry'];
  // A colleague's private wiki in the same workspace (both are in it), which the owner is not on.
  const theirs = await signedIn(base, colleague);
  const shared = (await (
    await theirs.get('/api/v1/users/me/workspaces')
  ).json()) as Schemas['UserWorkspace'][];
  expect(shared.map((space) => space.id)).toContain(wiki.workspaceId);
  const at = `/api/v1/w/${wiki.workspaceId}`;
  const hidden = (await (
    await theirs.post(`${at}/wikis`, { data: { title: 'Their notes', visibility: 'private' } })
  ).json()) as Schemas['Container'];
  const secret = (await (
    await theirs.post(`${at}/wikis/${hidden.id}/pages`, { data: { title: 'Their secret plan' } })
  ).json()) as Schemas['Page'];
  expect([entry.id, secret.id].every(Boolean)).toBe(true);
  const secrets = await wiki.add('Secrets', [
    paragraph(text('Mine '), reference(entry.id), text(' theirs '), reference(secret.id)),
    transclusion(entry.id),
    transclusion(secret.id, 'Steps'),
  ]);

  const page = await opened(browser, wiki.address(secrets), owner, WIDE);
  const errors = watchErrors(page);
  const body = page.getByTestId('page-body');
  await expect(body.getByText('An embedded note you cannot see')).toHaveCount(2);
  await expect(body.getByTestId('transclusion-heading')).toHaveCount(0);
  await expect(body).not.toContainText('Their secret plan');
  const chips = body.locator('[data-reference]');
  await expect(chips).toHaveCount(2);
  // A preview opens once the pointer has rested a quarter of a second, by a timer of the
  // page's: set from here on the test's clock, which is moved past it, the pointer come anew
  // from off every reference. Its window and its reading are asked for when the timer has run
  // out, not before, so that is waited for too. None opens, and the page asks for neither.
  await page.clock.install();
  const asked: string[] = [];
  const noted = (request: Request): void =>
    void asked.push(request.url(), request.postData() ?? '');
  page.on('request', noted);
  try {
    for (const chip of await chips.all()) {
      await expect(chip).toHaveAttribute('data-state', 'unseen');
      await page.mouse.move(0, 0);
      await untilRead(page, async () => {
        await chip.hover();
        await page.clock.runFor(600);
      });
      await expect(page.getByTestId('reference-preview')).toHaveCount(0);
    }
  } finally {
    page.off('request', noted);
  }
  expect(asked.filter((what) => [entry.id, secret.id].some((id) => what.includes(id)))).toEqual([]);
  // The local graph is the page alone, one link out and two: it says nothing links here.
  const graph = page.getByTestId('local-graph');
  for (const depth of ['1', '2']) {
    await graph.getByTestId(`local-graph-depth-${depth}`).click();
    await expect(graph.getByText('Nothing links here yet.')).toBeVisible();
    await expect(graph.getByTestId('local-graph-node')).toHaveCount(0);
  }
  await expect(page.locator('body')).not.toContainText('Their secret plan');
  expect(errors).toEqual([]);
  await page.context().close();
});
