/**
 * What the tests of the courses share, on the backend in memory and on the real server:
 * making one through "New", its address, and its tree of units, which is beside the page
 * where there is room and a drawer elsewhere.
 */
import { expect, type Locator, type Page } from '@playwright/test';

import type { CourseDraft, UnitDraft } from '../src/lib/state/course-types.ts';

import { WORKSPACE } from './address.ts';
import { atRest, chooseFromMenu, pressAtRest, showSidebar, sidebar } from './shell.support.ts';

const ID = '[0-9a-f-]{36}';

/** Any course's address, with or without a unit. */
export const ON_A_COURSE = new RegExp(`/w/${ID}/courses/(${ID})(/(${ID}))?$`);
/** Any unit of any course. */
export const ON_A_UNIT = new RegExp(`/w/${ID}/courses/(${ID})/(${ID})$`);

export const coursePath = (workspaceId: string, courseId: string, unitId?: string): string =>
  `/w/${workspaceId}/courses/${courseId}${unitId ? `/${unitId}` : ''}`;

export interface CoursePlace {
  workspaceId: string;
  courseId: string;
  unitId: string;
}

/** The course and the unit an address names; empty strings for what it does not. */
export function coursePlaceOf(address: string): CoursePlace {
  const { pathname } = new URL(address, 'http://here');
  const [, workspaceId = '', courseId = '', unitId = ''] =
    new RegExp(`^/w/(${ID})/courses/(${ID})(?:/(${ID}))?$`).exec(pathname) ?? [];
  return { workspaceId, courseId, unitId };
}

export const courseScreen = (page: Page): Locator => page.getByTestId('course-screen');
export const unitTree = (page: Page): Locator => page.getByTestId('unit-tree');
/** A chapter or a unit of the tree by its name. */
export const treeItem = (page: Page, name: string): Locator =>
  unitTree(page).getByRole('treeitem', { name, exact: true });
/** The editor of the unit shown's body. */
export const unitBody = (page: Page): Locator =>
  page.getByTestId('unit-body').locator('[contenteditable]').first();

/** The tree's items as drawn, each with its level and name. */
export async function treeShape(page: Page): Promise<string[]> {
  return unitTree(page)
    .getByRole('treeitem')
    .evaluateAll((items) =>
      items.map(
        (item) =>
          `${'  '.repeat(Number(item.getAttribute('aria-level')) - 1)}${item.getAttribute('aria-label') ?? ''}`,
      ),
    );
}

const treeOpener = (page: Page): Locator => page.getByTestId('open-unit-tree');

/**
 * Brings the tree into view: nothing to do in a wide pane, the drawer in a narrow one; done
 * once it has slid all the way in, so that what is pressed in it is where it was seen. Tried
 * again where the drawer went meanwhile: a course opened without a unit goes on to its first
 * one by itself, which puts the drawer away.
 */
export async function showTree(page: Page): Promise<void> {
  const [opener, tree] = [treeOpener(page), unitTree(page)];
  await expect(async () => {
    // Neither is there before the pane has been measured.
    await expect(opener.or(tree).filter({ visible: true }).first()).toBeVisible();
    // Not when the drawer is out already (the button is behind it then).
    if ((await opener.isVisible()) && (await opener.getAttribute('aria-expanded')) !== 'true') {
      await atRest(opener);
      await opener.click({ timeout: 2000 });
    }
    await expect(tree).toBeVisible({ timeout: 1000 });
    await atRest(tree);
    await expect(tree).toBeVisible({ timeout: 100 });
  }).toPass({ timeout: 15_000 });
}

/** Puts the tree's drawer away, where it is one; done once it has slid all the way out. */
export async function hideTree(page: Page): Promise<void> {
  const [opener, panel] = [treeOpener(page), page.getByTestId('unit-tree-panel')];
  if (!(await opener.isVisible()) || (await opener.getAttribute('aria-expanded')) !== 'true') {
    return;
  }
  await pressAtRest(panel.getByRole('button', { name: 'Close the units' }));
  await expect(opener).toHaveAttribute('aria-expanded', 'false');
  await expect(panel).toBeHidden();
}

/** Makes a course through "New" and waits for its screen; gives its identifier. */
export async function newCourse(
  page: Page,
  title: string,
  options: { open?: boolean; ownSpace?: boolean } = {},
): Promise<string> {
  await showSidebar(page);
  await sidebar(page).getByTestId('add-board').click();
  const picker = page.getByTestId('template-picker');
  await expect(picker).toBeVisible();
  await picker.getByTestId('new-title').fill(title);
  if (options.ownSpace) {
    await expect(picker.getByRole('radio')).toHaveCount(0);
  } else {
    await picker
      .getByTestId(options.open === false ? 'new-visibility-private' : 'new-visibility-open')
      .check();
  }
  await picker.getByTestId('new-course').click();
  await expect(page).toHaveURL(ON_A_COURSE);
  await expect(courseScreen(page)).toBeVisible();
  return coursePlaceOf(page.url()).courseId;
}

/** In the tree, which may be a drawer that is away (inert, so out of the roles' reach). */
const inTree = (page: Page, name: string): Locator =>
  unitTree(page).locator(`[role="treeitem"][aria-label="${name}"]`);

export async function addChapter(page: Page, title: string): Promise<void> {
  await showTree(page);
  await page.getByTestId('new-chapter').click();
  const dialog = page.getByTestId('chapter-name-dialog');
  await expect(dialog).toBeVisible();
  await dialog.getByTestId('chapter-name-input').fill(title);
  await dialog.getByTestId('chapter-name-submit').click();
  await expect(dialog).toBeHidden();
  await expect(inTree(page, title)).toBeAttached();
}

/** Gives the unit shown its title, as typed, and leaves the field; gives where it is. */
export async function nameTheUnit(page: Page, title: string): Promise<CoursePlace> {
  await expect(page.getByTestId('unit-title')).toBeFocused();
  await page.keyboard.type(title);
  await page.keyboard.press('Enter');
  await expect(inTree(page, title)).toBeAttached();
  return coursePlaceOf(page.url());
}

/** Makes the first unit of a course that has none. */
export async function createFirstUnit(page: Page, title: string): Promise<CoursePlace> {
  await page.getByTestId('course-first-unit').click();
  return nameTheUnit(page, title);
}

/** Makes a unit at the end of the tree. */
export async function addUnit(page: Page, title: string): Promise<CoursePlace> {
  await showTree(page);
  await page.getByTestId('new-unit').click();
  return nameTheUnit(page, title);
}

/** Opens the menu of a chapter or a unit in the tree and presses one of its lines. */
export async function unitAction(page: Page, label: string, action: string): Promise<void> {
  await showTree(page);
  await chooseFromMenu(
    page,
    unitTree(page).getByRole('button', { name: label, exact: true }),
    action,
  );
}

/** The day `offset` days from now, in UTC. */
export const utcDay = (offset: number): string =>
  new Date(Date.now() + offset * 86_400_000).toISOString().slice(0, 10);

/**
 * Makes an open course and its units on the backend in memory, as the reader or as somebody
 * else; `under` is the title of the chapter a unit goes into. Gives their identifiers.
 */
export async function seedCourse(
  page: Page,
  by: 'reader' | 'somebody',
  draft: Partial<CourseDraft> & { title: string },
  units: (UnitDraft & { title: string; under?: string })[],
): Promise<{ courseId: string; unitIds: string[] }> {
  return page.evaluate(
    async ({ workspaceId, who, course, drafts }) => {
      const { backend, someoneElse } = window.fvociDev;
      const { course: courses } = who === 'reader' ? backend : someoneElse();
      const made = await courses.createCourse(workspaceId, { visibility: 'open', ...course });
      const ids = new Map<string, string>();
      for (const { under = '', ...unit } of drafts) {
        const parentId = under === '' ? '' : ids.get(under);
        if (parentId === undefined) throw new Error(`no chapter "${under}" before "${unit.title}"`);
        ids.set(unit.title, (await courses.createUnit(made.id, { ...unit, parentId })).id);
      }
      return { courseId: made.id, unitIds: [...ids.values()] };
    },
    { workspaceId: WORKSPACE, who: by, course: draft, drafts: units },
  );
}

/** A unit or a chapter as a public link gives it; its body comes with it alone. */
interface SharedUnit extends UnitDraft {
  id: string;
  title: string;
  body?: object;
  order?: string;
  createdAt?: number;
  updatedAt?: number;
}

/**
 * Stands in for the API a public link of a course reads: the course, the list of its units
 * and each of them. What it is asked for that has one of `forbidden` in its path is refused,
 * and is in the list this gives.
 */
export async function serveSharedCourse(
  page: Page,
  shared: { id: string; title: string; units: SharedUnit[] },
  forbidden: string[] = [],
): Promise<string[]> {
  const at = { createdAt: 1, updatedAt: 1 };
  const by = { createdBy: '', modifiedBy: '' };
  const course = { id: shared.id, workspaceId: '', kind: 'course', title: shared.title };
  const look = { visibility: 'private', icon: '', description: '' };
  const listed = shared.units.map(({ body, ...unit }) => {
    const entry = { kind: 'unit', parentId: '', order: 'a', ...at, ...unit };
    return { entry, whole: { ...entry, ...by, courseId: shared.id, body: body ?? null } };
  });
  const base = `/api/v1/shared/${shared.id}`;
  const answers = new Map<string, object>([
    [base, { ...course, ...look, cardProperties: [], properties: {}, ...by, ...at }],
    [`${base}/units`, listed.map(({ entry }) => entry)],
  ]);
  for (const { whole } of listed) answers.set(`${base}/units/${whole.id}`, whole);

  const refused: string[] = [];
  await page.route('**/api/v1/**', async (route) => {
    const { pathname } = new URL(route.request().url());
    const json = answers.get(pathname);
    if (forbidden.some((part) => pathname.includes(part))) {
      refused.push(pathname);
      await route.fulfill({ status: 500, json: { detail: 'forbidden on shared link' } });
    } else if (json) {
      await route.fulfill({ json });
    } else {
      await route.fulfill({ status: 404, json: { detail: 'not found' } });
    }
  });
  return refused;
}
