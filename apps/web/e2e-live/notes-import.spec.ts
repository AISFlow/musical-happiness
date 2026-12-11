/**
 * Notes imported on the real server from the settings: an Evernote `.enex` with an
 * attached image becomes a wiki named after it, and a Roam JSON export grouped by
 * month puts its pages under their year and month and its daily notes under the
 * journals, each import told in a summary with a link to its wiki.
 */
import { createHash } from 'node:crypto';

import { expect, test, type APIRequestContext } from '@playwright/test';

import { sidebar } from '../e2e/shell.support.ts';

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

/** A PNG of one pixel. */
const PIXEL = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
  'base64',
);

function enex(hash: string): string {
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE en-export SYSTEM "http://xml.evernote.com/pub/evernote-export4.dtd">
<en-export export-date="20240101T000000Z" application="Evernote" version="10.0">
<note><title>Pancakes</title><created>20230102T030405Z</created><tag>breakfast</tag>
<content><![CDATA[<en-note><h1>Pancakes</h1><div><en-todo checked="true"/>flour</div><en-media hash="${hash}" type="image/png"/></en-note>]]></content>
<resource><data encoding="base64">
${PIXEL.toString('base64')}
</data><mime>image/png</mime><resource-attributes><file-name>stack.png</file-name></resource-attributes></resource>
</note>
</en-export>
`;
}

async function wikiPages(api: APIRequestContext, workspaceId: string, title: string) {
  const wikis = (await (
    await api.get(`/api/v1/w/${workspaceId}/wikis`)
  ).json()) as Schemas['Container'][];
  const wiki = wikis.find((one) => one.title === title);
  expect(wiki, `wiki ${title}`).toBeDefined();
  return (await (
    await api.get(`/api/v1/w/${workspaceId}/wikis/${wiki?.id ?? ''}/pages`)
  ).json()) as Schemas['PageNode'][];
}

test('Evernote and Roam exports become wikis, grouped by month when asked', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('notes-importer');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const seed = await makeBoard(api, { title: 'Seed Board', cards: [] });

  const errors = watchErrors(page);
  await page.goto(boardPath(seed, seed.viewId));
  await signInOnPage(page, owner);
  await sidebar(page).getByTestId('open-settings').click();
  const settings = page.getByTestId('settings-dialog');

  // 1. An Evernote notebook, its image attached by the MD5 of its bytes.
  await settings.getByRole('radio', { name: /Evernote/i }).click();
  await expect(settings.getByTestId('import-hint')).toContainText('.enex');
  const hash = createHash('md5').update(PIXEL).digest('hex');
  await settings.getByTestId('import-archive').setInputFiles({
    name: 'Recipes.enex',
    mimeType: 'application/xml',
    buffer: Buffer.from(enex(hash), 'utf8'),
  });
  const summary = settings.getByTestId('import-summary');
  await expect(summary.getByTestId('import-counts')).toContainText('Wikis: 1');
  await expect(summary.getByTestId('import-counts')).toContainText('Pages: 1');
  await expect(summary.getByTestId('import-counts')).toContainText('Files: 1');
  await expect(summary.getByTestId('import-created-link')).toContainText('Recipes');
  const recipes = await wikiPages(api, seed.workspaceId, 'Recipes');
  expect(recipes.map((one) => one.title)).toEqual(['Pancakes']);

  // 2. A Roam graph, grouped by the month each page was made.
  await settings.getByRole('radio', { name: /Roam/i }).click();
  await settings.getByTestId('import-group-by-month').check();
  const roam = [
    {
      title: 'Topic',
      'create-time': Date.UTC(2020, 8, 13),
      children: [{ string: '{{[[TODO]]}} read', uid: 'aaaaaaaaa' }],
    },
    {
      title: 'January 31st, 2024',
      children: [{ string: 'about [[Topic]] and ((aaaaaaaaa))', uid: 'bbbbbbbbb' }],
    },
  ];
  await settings.getByTestId('import-archive').setInputFiles({
    name: 'roam.json',
    mimeType: 'application/json',
    buffer: Buffer.from(JSON.stringify(roam), 'utf8'),
  });
  await expect(summary.getByTestId('import-created-link')).toContainText('Roam Research');
  const pages = await wikiPages(api, seed.workspaceId, 'Roam Research');
  const byTitle = new Map(pages.map((one) => [one.title, one]));
  // Each page is there: two that are not would have the same parent, none.
  const named = (title: string): Schemas['PageNode'] => {
    const found = byTitle.get(title);
    if (!found) throw new Error(`no page ${title} among ${[...byTitle.keys()].join(', ')}`);
    return found;
  };
  expect(named('Topic').parentId).toBe(named('2020-09').id);
  expect(named('2024-01-31').parentId).toBe(named('2024-01').id);
  expect(named('2024').parentId).toBe(named('일간 노트 / Journals').id);

  await summary.getByTestId('import-created-link').filter({ hasText: 'Roam Research' }).click();
  await expect(settings).toBeHidden();
  await api.dispose();
  expect(errors).toEqual([]);
});
