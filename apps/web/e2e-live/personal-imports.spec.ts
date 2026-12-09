/**
 * Live end-to-end verification for Wave 29T personal migrations:
 * 1. Board `.ics` Calendar import + repeated `.ics` `UID` deduplication + `Todoist` CSV import,
 * 2. Personal-space `DiaryPage` overflow menu `"Import Day One (.zip)"` preserving existing
 *    diary text beneath an `HH:MM` divider and streaming `photos/*`.
 */
import { crc32 } from 'node:zlib';

import { expect, test, type APIRequestContext } from '@playwright/test';

import { topBar } from '../e2e/shell.support.ts';

import {
  boardPath,
  makeBoard,
  person,
  putAwayWelcomeBoard,
  register,
  type Schemas,
  signedIn,
  signInOnPage,
  watchErrors,
} from './support.ts';

test.use({ locale: 'en-US', timezoneId: 'Asia/Seoul' });

const TINY_PNG = Buffer.from(
  '89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000a49444154789c63000100000500010d0a2db40000000049454e44ae426082',
  'hex',
);

function buildStoredZip(entries: readonly { name: string; content: string | Buffer }[]): Buffer {
  const locals: Buffer[] = [];
  const centrals: Buffer[] = [];
  let offset = 0;
  for (const entry of entries) {
    const nameBytes = Buffer.from(entry.name, 'utf8');
    const data = Buffer.isBuffer(entry.content)
      ? entry.content
      : Buffer.from(entry.content, 'utf8');
    const crc = crc32(data) >>> 0;

    const local = Buffer.alloc(30 + nameBytes.length);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(0x0800, 6);
    local.writeUInt16LE(0, 8);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(data.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(nameBytes.length, 26);
    nameBytes.copy(local, 30);
    locals.push(local, data);

    const central = Buffer.alloc(46 + nameBytes.length);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(0x0800, 8);
    central.writeUInt16LE(0, 10);
    central.writeUInt32LE(crc, 16);
    central.writeUInt32LE(data.length, 20);
    central.writeUInt32LE(data.length, 24);
    central.writeUInt16LE(nameBytes.length, 28);
    central.writeUInt32LE(offset, 42);
    nameBytes.copy(central, 46);
    centrals.push(central);
    offset += local.length + data.length;
  }
  const centralDir = Buffer.concat(centrals);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(centralDir.length, 12);
  eocd.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, centralDir, eocd]);
}

async function cardTitles(
  api: APIRequestContext,
  { workspaceId, boardId }: { workspaceId: string; boardId: string },
): Promise<string[]> {
  const answer = await api.get(`/api/v1/w/${workspaceId}/boards/${boardId}/cards?perPage=200`);
  expect(answer.ok()).toBe(true);
  return ((await answer.json()) as Schemas['Block'][]).map((card) => card.title);
}

test('imports .ics with UID deduplication, Todoist CSV tasks, and Day One (.zip) into personal diary', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('migrator29t');
  await register(base, owner);
  const api = await signedIn(base, owner);
  await putAwayWelcomeBoard(api);
  const errors = watchErrors(page);
  await page.goto('/');
  await signInOnPage(page, owner);

  // 1. Board external import: .ics events + repeated .ics UID deduplication + Todoist CSV.
  const place = await makeBoard(api, { title: 'Migration Target', cards: [] });
  await page.goto(boardPath(place, place.viewId));
  await expect(page.getByTestId('view-header')).toBeVisible();

  const icsContent = [
    'BEGIN:VCALENDAR',
    'VERSION:2.0',
    'BEGIN:VEVENT',
    'UID:live-ics-1@fvoci.test',
    'SUMMARY:Quarterly Planning',
    'DTSTART;TZID=Asia/Seoul:20260518T100000',
    'DTEND;TZID=Asia/Seoul:20260518T113000',
    'RRULE:FREQ=MONTHLY;INTERVAL=1',
    'END:VEVENT',
    'END:VCALENDAR',
    '',
  ].join('\r\n');

  await page.getByTestId('view-header').locator('[data-tool="more"]').click();
  await page.getByRole('menuitem', { name: 'Import spreadsheet…' }).click();
  const dialog = page.getByTestId('import-spreadsheet-dialog');
  await dialog.getByText('Calendar & tasks (.ics, Todoist…)', { exact: true }).click();
  await expect(dialog.getByTestId('import-external-form')).toBeVisible();
  await dialog.getByTestId('import-external-file').setInputFiles({
    name: 'calendar.ics',
    mimeType: 'text/calendar',
    buffer: Buffer.from(icsContent, 'utf8'),
  });
  await dialog.getByTestId('import-external-submit').click();
  // The board had no due date or done rule, which a repeating event needs: the import
  // sets them, and says so before the dialog closes.
  await expect(dialog.getByTestId('import-external-result-count')).toContainText('1');
  await expect(dialog.getByTestId('import-external-warnings')).toContainText('done rule');
  await dialog.getByTestId('import-external-done').click();
  await expect(dialog).toHaveCount(0);
  await expect.poll(() => cardTitles(api, place)).toEqual(['Quarterly Planning']);

  // Re-import the same .ics -> skipped duplicate summary shown, card count stays 1!
  await page.getByTestId('view-header').locator('[data-tool="more"]').click();
  await page.getByRole('menuitem', { name: 'Import spreadsheet…' }).click();
  await dialog.getByText('Calendar & tasks (.ics, Todoist…)', { exact: true }).click();
  await dialog.getByTestId('import-external-file').setInputFiles({
    name: 'calendar.ics',
    mimeType: 'text/calendar',
    buffer: Buffer.from(icsContent, 'utf8'),
  });
  await dialog.getByTestId('import-external-submit').click();
  await expect(dialog.getByTestId('import-external-result-count')).toContainText('0');
  await expect(dialog.getByTestId('import-external-skipped')).toContainText('Quarterly Planning');
  await dialog.getByTestId('import-external-done').click();
  await expect(dialog).toHaveCount(0);
  expect(await cardTitles(api, place)).toEqual(['Quarterly Planning']);

  // Todoist CSV append onto the same board.
  const todoistCsv = [
    'TYPE,CONTENT,DESCRIPTION,PRIORITY,INDENT,DATE',
    'section,Backlog,,,,',
    'task,Ship Todoist importer,Checklist ready,1,1,2026-05-20',
    '',
  ].join('\n');
  await page.getByTestId('view-header').locator('[data-tool="more"]').click();
  await page.getByRole('menuitem', { name: 'Import spreadsheet…' }).click();
  await dialog.getByText('Calendar & tasks (.ics, Todoist…)', { exact: true }).click();
  await dialog.getByTestId('import-external-format').selectOption('todoist');
  await dialog.getByTestId('import-external-file').setInputFiles({
    name: 'todoist.csv',
    mimeType: 'text/csv',
    buffer: Buffer.from(todoistCsv, 'utf8'),
  });
  await dialog.getByTestId('import-external-submit').click();
  await expect(dialog).toHaveCount(0);
  await expect
    .poll(async () => (await cardTitles(api, place)).sort())
    .toEqual(['Quarterly Planning', 'Ship Todoist importer']);

  // 2. Personal-space DiaryPage -> quiet "Import Day One (.zip)" menu item.
  const workspaces = (await (
    await api.get('/api/v1/users/me/workspaces')
  ).json()) as Schemas['UserWorkspace'][];
  const own = workspaces.find((w) => w.kind === 'personal');
  if (!own) throw new Error('missing personal space');
  const madeDiary = await api.post(`/api/v1/w/${own.id}/diaries`, { data: { ifNone: true } });
  expect(madeDiary.ok()).toBe(true);
  const diary = (await madeDiary.json()) as Schemas['Container'];

  // Seed existing user text on 2025-04-12 before Day One import.
  const seededRes = await api.post(`/api/v1/w/${own.id}/diaries/${diary.id}/entries`, {
    data: { date: '2025-04-12' },
  });
  const seeded = (await seededRes.json()) as Schemas['DiaryEntry'];
  await api.patch(`/api/v1/w/${own.id}/diaries/${diary.id}/entries/${seeded.id}`, {
    data: {
      readAt: seeded.updatedAt,
      body: {
        type: 'doc',
        content: [
          { type: 'paragraph', content: [{ type: 'text', text: 'Pre-existing diary line.' }] },
        ],
      },
    },
  });

  await page.goto(`/w/${own.id}/diaries/${diary.id}/04-12?year=2025`);
  await expect(page.getByTestId('diary-page')).toBeVisible();
  await expect(page.getByTestId('diary-page')).toContainText('Pre-existing diary line.');

  await topBar(page).getByTestId('diary-menu').click();
  await page.getByRole('menuitem', { name: 'Import Day One (.zip)' }).click();
  const dayOneDialog = page.getByTestId('import-dayone-dialog');
  await expect(dayOneDialog).toBeVisible();

  const dayOneZip = buildStoredZip([
    {
      name: 'Journal.json',
      content: JSON.stringify({
        entries: [
          {
            uuid: 'LIVE-D1',
            creationDate: '2025-04-12T05:20:00Z',
            timeZone: 'Asia/Seoul',
            text: 'Imported Day One memory.\n\n![](dayone-moment://LIVEPIC)',
            starred: true,
            tags: ['memory'],
            photos: [
              {
                identifier: 'LIVEPIC',
                md5: '11111111111111111111111111111111',
                type: 'png',
                orderInEntry: 0,
              },
            ],
          },
        ],
      }),
    },
    { name: 'photos/11111111111111111111111111111111.png', content: TINY_PNG },
  ]);

  await dayOneDialog.getByTestId('import-dayone-file').setInputFiles({
    name: 'DayOneExport.zip',
    mimeType: 'application/zip',
    buffer: dayOneZip,
  });
  await dayOneDialog.getByTestId('import-dayone-submit').click();
  await expect(dayOneDialog.getByTestId('import-dayone-summary-text')).toHaveText(
    'Imported 1 entries and 1 photos.',
  );
  await dayOneDialog.getByTestId('import-dayone-done').click();
  await expect(dayOneDialog).toHaveCount(0);

  // Both pre-existing user text AND appended 14:20 KST Day One entry appear on 2025-04-12!
  await expect(page.getByTestId('diary-page')).toContainText('Pre-existing diary line.');
  await expect(page.getByTestId('diary-page')).toContainText('14:20');
  await expect(page.getByTestId('diary-page')).toContainText('Imported Day One memory.');
  expect(errors).toEqual([]);
});
