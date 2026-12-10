/**
 * Live server end-to-end verification for Wave 29V — the Migration Hub's academic & LMS
 * formats (`/w/{workspaceId}/migrate`):
 * - The library's quick-import link opens the hub on the academic bridge with EndNote marked
 * - The format cards fit `390×844`, `1280×800`, `1920×1080` and `2560×1440`
 * - EndNote XML lands in the importer's library, a Canvas cartridge becomes a course whose
 *   outline links back to the hub, and an Anki deck becomes the importer's FSRS cards
 */
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

import { expect, test, type Page } from '@playwright/test';

import { person, register, signedIn, signInOnPage, watchErrors } from './support.ts';
import { buildStoredZip } from './zip.support.ts';

const ENDNOTE_XML = `<?xml version="1.0" encoding="UTF-8"?><xml><records><record><ref-type name="Journal Article">17</ref-type><contributors><authors><author><style face="normal">LeCun, Yann</style></author></authors></contributors><titles><title><style face="normal">Deep learning</style></title></titles><periodical><full-title>Nature</full-title></periodical><dates><year>2015</year></dates><electronic-resource-num>10.1038/nature14539</electronic-resource-num></record><record><titles><title>Attention Is All You Need</title></titles><dates><year>2017</year></dates></record></records></xml>`;

const MANIFEST = `<?xml version="1.0" encoding="UTF-8"?><manifest identifier="m"><metadata><lom><general><title><string>Databases 101</string></title></general></lom></metadata><organizations><organization identifier="o"><item identifier="root"><item identifier="m1"><title>Week 1</title><item identifier="i1" identifierref="r1"><title>Relational model</title></item></item></item></organization></organizations><resources><resource identifier="r1" type="webcontent" href="wiki_content/notes.html"><file href="wiki_content/notes.html"/></resource></resources></manifest>`;

/** An Anki 2.1 collection of one basic note, reviewed once, as a deck package. */
function ankiDeck(): Buffer {
  const dir = mkdtempSync(join(tmpdir(), 'fvoci-apkg-'));
  try {
    const path = join(dir, 'collection.anki2');
    const db = new DatabaseSync(path);
    db.exec(`
      CREATE TABLE col (crt integer, models text, decks text);
      CREATE TABLE notes (id integer, mid integer, tags text, flds text);
      CREATE TABLE cards (id integer, nid integer, did integer, ord integer, type integer, queue integer, due integer, ivl integer, factor integer, reps integer, lapses integer);
      INSERT INTO col VALUES (1700000000, '{"1":{"type":0,"flds":[{"name":"Front","ord":0},{"name":"Back","ord":1}],"tmpls":[{"qfmt":"{{Front}}","afmt":"{{Back}}","ord":0}]}}', '{"1":{"name":"Vocabulary"}}');
      INSERT INTO notes VALUES (1, 1, 'vocab', 'serendipity' || char(31) || 'a happy accident');
      INSERT INTO cards VALUES (1, 1, 1, 0, 2, 2, 800, 30, 2500, 4, 0);
    `);
    db.close();
    return buildStoredZip([{ name: 'collection.anki2', content: readFileSync(path) }]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

async function upload(page: Page, name: string, buffer: Buffer): Promise<void> {
  await page.getByTestId('migration-file-input').setInputFiles({
    name,
    mimeType: 'application/octet-stream',
    buffer,
  });
  await expect(page.getByTestId('migration-preview-step')).toBeVisible();
}

async function commitAndLaunch(page: Page): Promise<void> {
  await page.getByTestId('migration-commit-button').click();
  await expect(page.getByTestId('migration-launchpad')).toBeVisible();
}

test.use({ locale: 'en-US' });

test('academic & LMS formats: quick-import link, format cards across viewports, EndNote, Canvas and Anki imports', async ({
  page,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const owner = person('mig-academic');
  await register(base, owner);
  const api = await signedIn(base, owner);
  // The person's own space: the shared workspace is every spec's, and what this one
  // imports should be where no later spec finds it.
  const listed = (await (await api.get('/api/v1/users/me/workspaces')).json()) as {
    id: string;
    kind: string;
  }[];
  const ws = listed.find((one) => one.kind === 'personal')?.id ?? '';
  expect(ws).not.toBe('');

  const errors = watchErrors(page);
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/');
  await signInOnPage(page, owner);
  await page.goto(`/w/${ws}/library`);

  // The library links to the hub with EndNote marked on the academic bridge.
  await page.getByTestId('quick-import-bibliography').click();
  await expect(page).toHaveURL(new RegExp(`/w/${ws}/migrate$`));
  const hub = page.getByTestId('migration-hub-page');
  await expect(page.getByTestId('bridge-pill-academic_lms')).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await expect(page.getByTestId('academic-format-bibliography')).toHaveAttribute(
    'aria-current',
    'true',
  );

  for (const vp of [
    { width: 390, height: 844, layout: 'stacked' },
    { width: 1280, height: 800, layout: 'two-pane' },
    { width: 1920, height: 1080, layout: 'wide' },
    { width: 2560, height: 1440, layout: 'wide' },
  ] as const) {
    await page.setViewportSize({ width: vp.width, height: vp.height });
    await expect(hub).toHaveAttribute('data-layout', vp.layout);
    await expect(page.getByTestId('academic-format-cards')).toBeVisible();
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth > window.innerWidth,
    );
    expect(overflow).toBe(false);
  }
  await page.setViewportSize({ width: 1280, height: 800 });

  // EndNote XML: into the importer's library.
  await upload(page, 'My Library.xml', Buffer.from(ENDNOTE_XML, 'utf8'));
  await expect(page.getByTestId('migration-detected-product')).toContainText('EndNote');
  await commitAndLaunch(page);
  await expect(
    page.getByTestId('launchpad-counts').getByText('References: 2', { exact: true }),
  ).toBeVisible();
  const items = await api.get(`/api/v1/w/${ws}/library/items?scope=mine`);
  expect(await items.text()).toContain('Deep learning');

  // A Canvas cartridge: a course, whose outline links back to the hub.
  await page.getByTestId('launchpad-import-another').click();
  const cartridge = buildStoredZip([
    { name: 'imsmanifest.xml', content: MANIFEST },
    { name: 'wiki_content/notes.html', content: '<p>A relation is a set of tuples.</p>' },
    { name: 'course_settings/canvas_export.txt', content: 'canvas' },
  ]);
  await upload(page, 'db101.imscc', cartridge);
  await expect(page.getByTestId('migration-detected-product')).toContainText('Canvas');
  await expect(page.getByTestId('academic-format-common_cartridge')).toHaveAttribute(
    'aria-current',
    'true',
  );
  await commitAndLaunch(page);
  const course = page.getByTestId('launchpad-container-link').filter({ hasText: 'Databases 101' });
  await course.click();
  await expect(page).toHaveURL(new RegExp(`/w/${ws}/courses/`));
  await expect(page.getByText('Week 1').first()).toBeVisible();
  await expect(page.getByTestId('quick-import-common_cartridge')).toBeVisible();

  // An Anki deck: the importer's FSRS cards, reviews kept.
  await page.getByTestId('quick-import-common_cartridge').click();
  await expect(page).toHaveURL(new RegExp(`/w/${ws}/migrate$`));
  await upload(page, 'vocab.apkg', ankiDeck());
  await expect(page.getByTestId('migration-detected-product')).toContainText('Anki');
  await expect(page.getByTestId('migration-keep-scheduling')).toBeChecked();
  await commitAndLaunch(page);
  const cards = await api.get(`/api/v1/w/${ws}/learning/fsrs/cards`);
  const deck = (await cards.json()) as {
    totalCount: number;
    cards: { reps: number }[];
  };
  expect(deck.totalCount).toBe(1);
  expect(deck.cards[0]?.reps).toBe(4);

  await api.dispose();
  expect(errors).toEqual([]);
});
