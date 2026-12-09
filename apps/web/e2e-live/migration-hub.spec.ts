/**
 * Live server end-to-end verification for Wave 29W — Soft-Landing Migration Wizard Hub
 * (`/w/{workspaceId}/migrate`):
 * - Linked quietly from Workspace Settings (`ArchiveImportSection`)
 * - 6-source Concept & Terminology Bridge before upload
 * - Read-only dry-run format sniffing + multi-member author mapping + fallback attribution
 * - 3-Minute Soft-Landing Launchpad 1-click navigation into newly created Wiki and Board
 * - Responsive across `390×844`, `1280×800`, `1920×1080`, and `2560×1440`.
 */
import { crc32 } from 'node:zlib';

import { expect, test } from '@playwright/test';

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

test.use({ locale: 'en-US' });

test('Soft-Landing Migration Wizard Hub sniffs Notion ZIP & Trello JSON, maps authors, and launches created spaces across viewports', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('mig-owner');
  const teammate = person('mig-mate');
  await register(base, owner);
  await register(base, teammate);

  const api = await signedIn(base, owner);
  const mateApi = await signedIn(base, teammate);
  const mateMe = (await (await mateApi.get('/api/v1/users/me')).json()) as Schemas['User'];

  const seedBoard = await makeBoard(api, {
    title: `Seed ${Date.now().toString(36)}`,
    cards: [{ title: 'Anchor', status: 'To do' }],
  });

  const errors = watchErrors(page);
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(boardPath(seedBoard, seedBoard.viewId));
  await signInOnPage(page, owner);

  // Open Workspace Settings -> ArchiveImportSection -> click "Move from another service".
  await sidebar(page).getByTestId('open-settings').click();
  const settings = page.getByTestId('settings-dialog');
  await expect(settings.getByTestId('open-migration-hub')).toBeVisible();
  await settings.getByTestId('open-migration-hub').click();

  await expect(page).toHaveURL(new RegExp(`/w/${seedBoard.workspaceId}/migrate$`));
  const hub = page.getByTestId('migration-hub-page');
  await expect(hub).toBeVisible();

  // Verify responsive layout & zero horizontal overflow across 390x844, 1280x800, 1920x1080, 2560x1440.
  for (const vp of [
    { width: 390, height: 844, expectedLayout: 'stacked' },
    { width: 1280, height: 800, expectedLayout: 'two-pane' },
    { width: 1920, height: 1080, expectedLayout: 'wide' },
    { width: 2560, height: 1440, expectedLayout: 'wide' },
  ] as const) {
    await page.setViewportSize({ width: vp.width, height: vp.height });
    await expect(hub).toHaveAttribute('data-layout', vp.expectedLayout);
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth > window.innerWidth,
    );
    expect(overflow).toBe(false);
    if (vp.width === 390) {
      const pillBox = await page.getByTestId('bridge-pill-notion').boundingBox();
      expect(pillBox?.height ?? 0).toBeGreaterThanOrEqual(44);
    }
  }

  await page.setViewportSize({ width: 1280, height: 800 });

  // Concept & Terminology Bridge pills work before upload.
  await page.getByTestId('bridge-pill-obsidian').click();
  await expect(page.getByTestId('bridge-pill-obsidian')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('concept-bridge-table')).toContainText('Vault');

  // 1) Notion ZIP dry-run inspect -> commit -> Launchpad -> import another.
  const notionZip = buildStoredZip([
    {
      name: 'Team Handbook a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4.md',
      content: '# Team Handbook\n\nWelcome to our migrated Notion workspace.\n',
    },
  ]);
  await page.getByTestId('migration-file-input').setInputFiles({
    name: 'notion-export.zip',
    mimeType: 'application/zip',
    buffer: notionZip,
  });

  await expect(page.getByTestId('migration-preview-step')).toBeVisible();
  await expect(page.getByTestId('migration-detected-product')).toContainText('Notion');
  await expect(page.getByTestId('bridge-pill-notion')).toHaveAttribute('aria-pressed', 'true');

  await page.getByTestId('migration-commit-button').click();
  await expect(page.getByTestId('migration-launchpad')).toBeVisible();
  await expect(page.getByTestId('launchpad-container-link').first()).toBeVisible();
  await expect(page.getByTestId('launchpad-tip-item')).toHaveCount(3);

  await page.getByTestId('launchpad-import-another').click();
  await expect(page.getByTestId('migration-dropzone')).toBeVisible();

  // 2) Trello JSON dry-run inspect with external authors -> map 1st to teammate, leave 2nd unmapped -> commit -> 1-click jump!
  const trelloTitle = `Migrated Trello ${Date.now().toString(36)}`;
  const trelloJson = JSON.stringify({
    name: trelloTitle,
    lists: [{ id: 'list-1', name: 'Doing', closed: false, pos: 1 }],
    members: [
      { id: 'tm-1', fullName: 'Mapped Author', username: 'mapped_author' },
      { id: 'tm-2', fullName: 'Former Contractor', username: 'former_contractor' },
    ],
    cards: [
      {
        id: 'tc-1',
        name: 'Mapped Teammate Card',
        desc: 'Assigned to active member',
        idList: 'list-1',
        closed: false,
        pos: 1,
        idMembers: ['tm-1'],
        attachments: [],
      },
      {
        id: 'tc-2',
        name: 'Unmapped Attribution Card',
        desc: 'Original contractor notes',
        idList: 'list-1',
        closed: false,
        pos: 2,
        idMembers: ['tm-2'],
        attachments: [],
      },
    ],
    actions: [],
  });

  await page.getByTestId('migration-file-input').setInputFiles({
    name: 'trello-board.json',
    mimeType: 'application/json',
    buffer: Buffer.from(trelloJson, 'utf8'),
  });

  await expect(page.getByTestId('migration-preview-step')).toBeVisible();
  await expect(page.getByTestId('migration-detected-product')).toContainText('Trello');
  await expect(page.getByTestId('bridge-pill-trello_jira_linear')).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await expect(page.getByTestId('migration-author-mapper')).toBeVisible();

  const authorSelects = page.getByTestId('migration-author-select');
  await expect(authorSelects).toHaveCount(2);
  await authorSelects.nth(0).selectOption(mateMe.id);
  await authorSelects.nth(1).selectOption('');

  await page.getByTestId('migration-commit-button').click();
  await expect(page.getByTestId('migration-launchpad')).toBeVisible();

  const jumpLink = page.getByTestId('launchpad-container-link').filter({ hasText: trelloTitle });
  await expect(jumpLink).toBeVisible();
  await jumpLink.click();

  // 1-click Launchpad navigates directly into the newly created Trello board!
  await expect(page).toHaveURL(new RegExp(`/w/${seedBoard.workspaceId}/boards/`));
  await expect(page.getByText('Mapped Teammate Card')).toBeVisible();
  await expect(page.getByText('Unmapped Attribution Card')).toBeVisible();

  // Verify backend persisted mapped createdBy and preserved fallback attribution note ("가져옴: Former Contractor").
  const boards = (await (
    await api.get(`/api/v1/w/${seedBoard.workspaceId}/boards`)
  ).json()) as Schemas['Container'][];
  const createdBoard = boards.find((b) => b.title === trelloTitle);
  expect(createdBoard).toBeDefined();

  const cards = (await (
    await api.get(`/api/v1/w/${seedBoard.workspaceId}/boards/${createdBoard?.id ?? ''}/cards`)
  ).json()) as Schemas['Card'][];
  const mappedCard = cards.find((c) => c.title === 'Mapped Teammate Card');
  const unmappedCard = cards.find((c) => c.title === 'Unmapped Attribution Card');
  expect(mappedCard?.createdBy).toBe(mateMe.id);

  const detailRes = await api.get(
    `/api/v1/w/${seedBoard.workspaceId}/cards/${unmappedCard?.id ?? ''}`,
  );
  expect(detailRes.ok()).toBe(true);
  const detail = (await detailRes.json()) as Schemas['Card'];
  expect(JSON.stringify(detail.body)).toContain('가져옴: Former Contractor');

  await api.dispose();
  await mateApi.dispose();
  expect(errors).toEqual([]);
});
