/**
 * Enterprise and developer tools' exports on the real server, from the
 * workspace settings: a Jira CSV becomes a board of its issues with their
 * keys and comments, and a Confluence space (HTML export) a wiki of its
 * pages in their tree, each import told in its summary with a link to what
 * it made.
 */
import { crc32 } from 'node:zlib';

import { expect, test } from '@playwright/test';

import { boardLink, sidebar } from '../e2e/shell.support.ts';

import {
  boardPath,
  makeBoard,
  person,
  register,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US' });

/** A ZIP of `entries`, each stored as it is (no compression). */
function storedZip(entries: readonly [string, string][]): Buffer {
  const parts: Buffer[] = [];
  const directory: Buffer[] = [];
  let offset = 0;
  for (const [name, text] of entries) {
    const nameBytes = Buffer.from(name, 'utf8');
    const data = Buffer.from(text, 'utf8');
    const head = Buffer.alloc(30);
    head.writeUInt32LE(0x04034b50, 0);
    head.writeUInt16LE(20, 4);
    head.writeUInt16LE(0x0800, 6);
    head.writeUInt32LE(crc32(data) >>> 0, 14);
    head.writeUInt32LE(data.length, 18);
    head.writeUInt32LE(data.length, 22);
    head.writeUInt16LE(nameBytes.length, 26);
    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(0x0800, 8);
    central.writeUInt32LE(crc32(data) >>> 0, 16);
    central.writeUInt32LE(data.length, 20);
    central.writeUInt32LE(data.length, 24);
    central.writeUInt16LE(nameBytes.length, 28);
    central.writeUInt32LE(offset, 42);
    parts.push(head, nameBytes, data);
    directory.push(central, nameBytes);
    offset += head.length + nameBytes.length + data.length;
  }
  const centralBytes = Buffer.concat(directory);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(centralBytes.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...parts, centralBytes, end]);
}

const JIRA_CSV = [
  'Summary,Issue key,Issue Type,Status,Priority,Parent,Inward issue link (Blocks),Comment,Project name',
  'Portal epic,DEV-100,Epic,To Do,High,,,,Developer Portal',
  'Build API,DEV-108,Story,In Progress,Medium,DEV-100,,"31/Mar/24 6:49 AM;bob;Looks good",Developer Portal',
  'Ship UI,DEV-109,Story,To Do,Low,DEV-100,DEV-108,,Developer Portal',
].join('\n');

const SPACE: readonly [string, string][] = [
  [
    'ENG/index.html',
    '<html><head><title>Engineering</title></head><body><div id="main-content"><ul><li><a href="Home_10.html">Space Home</a><ul><li><a href="Runbook_11.html">Runbook</a></li></ul></li></ul></div></body></html>',
  ],
  [
    'ENG/Home_10.html',
    '<html><body><span id="title-text">Engineering : Space Home</span><div id="main-content"><div class="confluence-information-macro confluence-information-macro-information"><div class="confluence-information-macro-body"><p>Welcome aboard</p></div></div><p>See <a href="Runbook_11.html">the runbook</a>.</p></div></body></html>',
  ],
  [
    'ENG/Runbook_11.html',
    '<html><body><span id="title-text">Engineering : Runbook</span><div id="main-content"><div class="code panel pdl"><pre data-syntaxhighlighter-params="brush: bash">systemctl restart api</pre></div></div></body></html>',
  ],
];

test('a Jira CSV and a Confluence space import as a board and a wiki', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('tracker-importer');
  await register(base, owner);
  const api = await signedIn(base, owner);
  const seed = await makeBoard(api, { title: 'Seed Board', cards: [] });
  const errors = watchErrors(page);
  await page.goto(boardPath(seed, seed.viewId));
  await signInOnPage(page, owner);

  await sidebar(page).getByTestId('open-settings').click();
  const settings = page.getByTestId('settings-dialog');
  const summary = settings.getByTestId('import-summary');

  await settings.getByRole('radio', { name: /Jira/ }).click();
  await expect(settings.getByTestId('import-hint')).toContainText('Jira');
  await settings.getByTestId('import-archive').setInputFiles({
    name: 'jira-export.csv',
    mimeType: 'text/csv',
    buffer: Buffer.from(JIRA_CSV, 'utf8'),
  });
  await expect(summary.getByTestId('import-counts')).toContainText('Boards: 1');
  await expect(summary.getByTestId('import-counts')).toContainText('Cards: 3');
  await expect(summary.getByTestId('import-counts')).toContainText('Comments: 1');
  await expect(summary.getByTestId('import-created-link')).toContainText('Developer Portal');

  await settings.getByRole('radio', { name: /Confluence/ }).click();
  await settings.getByTestId('import-archive').setInputFiles({
    name: 'ENG-space.zip',
    mimeType: 'application/zip',
    buffer: storedZip(SPACE),
  });
  await expect(summary.getByTestId('import-counts')).toContainText('Wikis: 1');
  await expect(summary.getByTestId('import-counts')).toContainText('Pages: 2');
  await expect(summary.getByTestId('import-created-link')).toContainText('Engineering');

  await summary.getByTestId('import-created-link').click();
  await expect(settings).toBeHidden();
  await expect(boardLink(page, 'Developer Portal')).toBeVisible();
  await expect(page.getByTestId('wiki-screen').getByText('Space Home').first()).toBeVisible();

  await api.dispose();
  expect(errors).toEqual([]);
});
