/**
 * A wiki published as a site on the real server: its admin publishes it from the share
 * dialog (an address with the link it makes, copying allowed, indexing left off), the
 * server names it in the page's head with `noindex`, and anybody reads it without an
 * account: at 390 pixels with the contents in a drawer under the bar and targets as
 * tall as a finger, searched with ⌘K, in the dark, and copied after signing in, the
 * reader coming back to the site to do so; at 1280 pixels in two columns whose contents
 * fold away; at 1920 and 2560 in three, the page's headings beside it. Pictures go to
 * `target/screens/public-sites/` when `FVOCI_SCREENS` is set.
 */
import { expect, test, type APIRequestContext, type Browser, type Page } from '@playwright/test';

import { screensDir } from '../e2e/screens.ts';
import { pressInBar } from '../e2e/shell.support.ts';

import {
  person,
  register,
  type Schemas,
  signedIn,
  signInOnPage,
  uniqueName,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US' });

interface SiteWiki {
  workspaceId: string;
  wikiId: string;
  path: string;
}

async function answered<T>(answer: {
  ok(): boolean;
  status(): number;
  json(): Promise<unknown>;
}): Promise<T> {
  expect(answer.ok(), `status ${answer.status()}`).toBe(true);
  return (await answer.json()) as T;
}

const heading = (text: string) => ({
  type: 'heading',
  attrs: { level: 2 },
  content: [{ type: 'text', text }],
});
const paragraph = (text: string) => ({ type: 'paragraph', content: [{ type: 'text', text }] });

/** A wiki of the shared workspace: "Welcome" with two headings, a page below it, "Policies". */
async function makeSiteWiki(api: APIRequestContext, title: string): Promise<SiteWiki> {
  const workspaces = await answered<Schemas['UserWorkspace'][]>(
    await api.get('/api/v1/users/me/workspaces'),
  );
  const workspaceId = workspaces.find((one) => one.kind === 'shared')?.id ?? '';
  const wiki = await answered<Schemas['Container']>(
    await api.post(`/api/v1/w/${workspaceId}/wikis`, { data: { title, visibility: 'private' } }),
  );
  const at = `/api/v1/w/${workspaceId}/wikis/${wiki.id}/pages`;
  const make = async (pageTitle: string, parentId = '') =>
    answered<Schemas['Page']>(await api.post(at, { data: { title: pageTitle, parentId } }));
  const welcome = await make('Welcome');
  await make('Getting started', welcome.id);
  await make('Policies');
  const body = {
    type: 'doc',
    content: [
      heading('First week'),
      paragraph('Read the onboarding checklist before your first meeting.'),
      heading('Tools'),
      paragraph('Everything lives in one workspace.'),
    ],
  };
  await answered(
    await api.patch(`${at}/${welcome.id}`, { data: { readAt: welcome.updatedAt, body } }),
  );
  return { workspaceId, wikiId: wiki.id, path: `/w/${workspaceId}/wikis/${wiki.id}` };
}

async function shot(page: Page, name: string): Promise<void> {
  if (process.env.FVOCI_SCREENS !== '1') return;
  await page.screenshot({ path: `${screensDir('public-sites')}/${name}.png`, fullPage: false });
}

/** Nothing on the page is wider than it. */
async function fitsTheWidth(page: Page): Promise<void> {
  const { scrolled, wide } = await page.evaluate(() => ({
    scrolled: document.documentElement.scrollWidth,
    wide: window.innerWidth,
  }));
  expect(scrolled).toBeLessThanOrEqual(wide);
}

async function atLeastAFinger(page: Page, testId: string): Promise<void> {
  const box = await page.getByTestId(testId).first().boundingBox();
  expect(box?.height ?? 0).toBeGreaterThanOrEqual(44);
  expect(box?.width ?? 0).toBeGreaterThanOrEqual(44);
}

async function publish(
  browser: Browser,
  base: string,
  owner: ReturnType<typeof person>,
  wiki: SiteWiki,
  slug: string,
) {
  const context = await browser.newContext({
    locale: 'en-US',
    baseURL: base,
    viewport: { width: 1280, height: 800 },
  });
  const page = await context.newPage();
  const errors = watchErrors(page);
  await page.goto(wiki.path);
  await signInOnPage(page, owner);
  await pressInBar(page, 'share-wiki');
  const section = page.getByTestId('share-dialog').getByTestId('share-site-section');
  await expect(section.getByTestId('share-site-enabled')).toHaveAttribute('aria-checked', 'false');
  await section.getByTestId('share-site-enabled').click();
  await section.getByTestId('share-site-slug').fill('API');
  await expect(section.getByTestId('share-site-save')).toBeDisabled();
  await section.getByTestId('share-site-slug').fill(slug);
  await expect(section.getByTestId('share-site-address')).toHaveText(`${base}/s/${slug}`);
  await expect(section.getByTestId('share-site-search')).toHaveAttribute('aria-checked', 'true');
  await expect(section.getByTestId('share-site-indexing')).toHaveAttribute('aria-checked', 'false');
  await section.getByTestId('share-site-clone').click();
  await shot(page, 'settings');
  await section.getByTestId('share-site-save').click();
  await expect(section.getByTestId('share-site-open')).toHaveAttribute('href', `${base}/s/${slug}`);
  expect(errors).toEqual([]);
  await context.close();
}

test('a wiki published from its share dialog is read, searched and copied by anybody with its address', async ({
  browser,
  baseURL,
}) => {
  test.setTimeout(180_000);
  const base = baseURL ?? '';
  const owner = person('site-owner');
  const reader = person('site-reader');
  await register(base, owner);
  await register(base, reader);
  const api = await signedIn(base, owner);
  const title = uniqueName('Handbook');
  const wiki = await makeSiteWiki(api, title);
  const slug = `handbook-${Date.now().toString(36)}`;
  await publish(browser, base, owner, wiki, slug);

  // The server names the site in the head of its page, kept out of search engines.
  const head = await (await api.get(`/s/${slug}`)).text();
  expect(head).toContain(`<title>${title}</title>`);
  expect(head).toContain('<meta name="robots" content="noindex, nofollow" />');
  expect(head).toContain(`<meta property="og:title" content="${title}" />`);

  // On a phone, without an account.
  const phoneContext = await browser.newContext({
    locale: 'en-US',
    baseURL: base,
    viewport: { width: 390, height: 844 },
    hasTouch: true,
  });
  const phone = await phoneContext.newPage();
  const errors = watchErrors(phone);
  await phone.goto(`/s/${slug}`);
  await expect(phone.getByTestId('site-title')).toHaveText(title);
  await expect(phone.getByTestId('site-page-title')).toHaveText('Welcome');
  await expect(phone.locator('#site-contents')).toBeHidden();
  for (const target of ['site-contents-toggle', 'site-search', 'site-theme', 'site-clone']) {
    await atLeastAFinger(phone, target);
  }
  await fitsTheWidth(phone);
  await shot(phone, 'phone');
  await phone.getByTestId('site-contents-toggle').click();
  await expect(phone.locator('#site-contents')).toBeVisible();
  // A drawer of the page's width, over the page, which stays where it was.
  const drawer = await phone.locator('#site-contents').boundingBox();
  expect(drawer?.width ?? 0).toBeGreaterThan(380);
  expect(
    await phone.locator('#site-contents').evaluate((nav) => getComputedStyle(nav).position),
  ).toBe('fixed');
  await expect(phone.getByTestId('site-entry')).toHaveCount(3);
  const entry = await phone.getByTestId('site-entry').first().boundingBox();
  expect(entry?.height ?? 0).toBeGreaterThanOrEqual(44);
  await shot(phone, 'phone-contents');
  await phone.getByTestId('site-entry').filter({ hasText: 'Policies' }).click();
  await expect(phone.getByTestId('site-page-title')).toHaveText('Policies');
  await expect(phone.locator('#site-contents')).toBeHidden();
  await expect(phone).toHaveURL(new RegExp(`/s/${slug}/[0-9a-f-]+$`));

  await phone.keyboard.press('Control+k');
  const search = phone.getByTestId('site-search-dialog');
  await search.getByTestId('site-search-input').fill('onboarding checklist');
  await expect(search.getByTestId('site-search-hit')).toHaveCount(1);
  await search.getByTestId('site-search-hit').click();
  await expect(phone.getByTestId('site-page-title')).toHaveText('Welcome');
  // Picked, the search is forgotten: opened again, it starts empty.
  await phone.keyboard.press('Control+k');
  await expect(search.getByTestId('site-search-input')).toHaveValue('');
  await expect(search.getByTestId('site-search-hit')).toHaveCount(0);
  await phone.keyboard.press('Escape');
  await expect(search).toBeHidden();

  await phone.getByTestId('site-theme').click();
  await expect(phone.locator('html')).toHaveClass(/\bdark\b/);
  await shot(phone, 'phone-dark');

  // Copying asks a reader who is not signed in to sign in, and brings them back.
  await phone.getByTestId('site-clone').click();
  await phone.getByTestId('site-clone-sign-in').click();
  const form = phone.getByTestId('sign-in-form');
  await form.getByLabel(/^email address$/i).fill(reader.email);
  await form.getByLabel(/^password$/i).fill(reader.password);
  await form.getByRole('button', { name: /^sign in$/i }).click();
  await expect(phone).toHaveURL(new RegExp(`/s/${slug}(/[0-9a-f-]+)?$`));
  await phone.getByTestId('site-clone').click();
  const copying = phone.getByTestId('site-clone-dialog');
  await copying.getByTestId('site-clone-confirm').click();
  await expect(copying.getByTestId('site-clone-open')).toBeVisible();
  await shot(phone, 'phone-copied');
  expect(errors).toEqual([]);

  // The copy is the reader's, with the pages of the site.
  const readerApi = await signedIn(base, reader);
  const workspaces = await answered<Schemas['UserWorkspace'][]>(
    await readerApi.get('/api/v1/users/me/workspaces'),
  );
  const shared = workspaces.find((one) => one.kind === 'shared')?.id ?? '';
  const wikis = await answered<Schemas['Container'][]>(
    await readerApi.get(`/api/v1/w/${shared}/wikis`),
  );
  const copy = wikis.find((one) => one.title.includes(title) && one.id !== wiki.wikiId);
  expect(copy).toBeDefined();
  const pages = await answered<Schemas['Page'][]>(
    await readerApi.get(`/api/v1/w/${shared}/wikis/${copy?.id ?? ''}/pages`),
  );
  expect(pages.map((page) => page.title).sort()).toEqual([
    'Getting started',
    'Policies',
    'Welcome',
  ]);
  await phoneContext.close();

  // On wider screens: two columns at 1280 whose contents fold away, three at 1920 and 2560.
  for (const [width, height] of [
    [1280, 800],
    [1920, 1080],
    [2560, 1440],
  ] as const) {
    const context = await browser.newContext({
      locale: 'en-US',
      baseURL: base,
      viewport: { width, height },
    });
    const page = await context.newPage();
    const wideErrors = watchErrors(page);
    await page.goto(`/s/${slug}`);
    await expect(page.getByTestId('site-page-title')).toHaveText('Welcome');
    const contents = page.locator('#site-contents');
    const article = page.getByTestId('site-article');
    const outline = page.getByRole('complementary', { name: 'On this page' });
    await expect(contents).toBeVisible();
    await expect(page.getByTestId('site-clone')).toContainText(
      'Duplicate as template to my workspace',
    );
    const column = await contents.boundingBox();
    expect(column?.width ?? 0).toBeGreaterThan(200);
    const left = column?.x ?? -1;
    const middle = (await article.boundingBox())?.x ?? -1;
    expect(left).toBeLessThan(middle);
    if (width >= 1920) {
      await expect(outline).toBeVisible();
      expect((await outline.boundingBox())?.x ?? -1).toBeGreaterThan(middle);
      await expect(outline.getByRole('button')).toHaveText(['First week', 'Tools']);
    } else {
      await expect(outline).toBeHidden();
      await page.getByTestId('site-contents-toggle').click();
      await expect(contents).toBeHidden();
      await page.getByTestId('site-contents-toggle').click();
      await expect(contents).toBeVisible();
    }
    await page.keyboard.press('Control+k');
    await expect(page.getByTestId('site-search-dialog')).toBeVisible();
    await page.keyboard.press('Escape');
    await fitsTheWidth(page);
    await shot(page, `wide-${width}`);
    expect(wideErrors).toEqual([]);
    await context.close();
  }
});

test('an address that opens no site says so, as the server does', async ({ page, baseURL }) => {
  const answer = await page.request.get(`${baseURL ?? ''}/s/no-such-site-here`);
  expect(answer.status()).toBe(404);
  expect(answer.headers()['x-robots-tag']).toBe('noindex, nofollow');
  await page.goto('/s/no-such-site-here');
  await expect(page.getByText('There is no site here')).toBeVisible();
});
