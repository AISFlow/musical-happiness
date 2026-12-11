/**
 * Wave 25B live end-to-end verification against the real PostgreSQL 18 server,
 * 5-layer sandboxed PDF child extractor, and production web bundle:
 *
 * 1. Plain board route downloads ZERO library chunks, and none of the library's own words.
 * 2. Real WebDAV PDF upload triggers background extraction into `library_pages`;
 *    Library search returns the exact page number (`p.2`) with highlighted NFC snippet.
 * 3. `.bib` import is private by default (second member sees 0); owner visibility
 *    toggle shares it to the workspace immediately.
 * 4. Card citations dialog + Lab Citation Backlinks with negative permission check
 *    (second member sees open-board backlink and NEVER sees private-board backlink)
 *    plus 1-click backlink navigation.
 * 5. 390px mobile viewport layout has zero horizontal overflow and clean list↔detail flow.
 */
import { expect, test, type APIRequestContext } from '@playwright/test';

import { featureOnlyTexts, textsIn, watchScripts } from './feature-words.support.ts';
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

function buildTwoPagePdf(page1: string, page2: string): Buffer {
  const esc = (s: string) =>
    s.replaceAll('\\', '\\\\').replaceAll('(', '\\(').replaceAll(')', '\\)');
  const c1 = `BT /F1 12 Tf 72 720 Td (${esc(page1)}) Tj ET\n`;
  const c2 = `BT /F1 12 Tf 72 720 Td (${esc(page2)}) Tj ET\n`;
  const objs: string[] = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [4 0 R 6 0 R] /Count 2 >>',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R >>',
    `<< /Length ${Buffer.byteLength(c1)} >>\nstream\n${c1}\nendstream`,
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents 7 0 R >>',
    `<< /Length ${Buffer.byteLength(c2)} >>\nstream\n${c2}\nendstream`,
  ];
  let out = '%PDF-1.7\n';
  const offsets: number[] = [0];
  for (let i = 0; i < objs.length; i += 1) {
    offsets.push(Buffer.byteLength(out));
    out += `${i + 1} 0 obj\n${objs[i]}\nendobj\n`;
  }
  const xref = Buffer.byteLength(out);
  out += `xref\n0 ${offsets.length}\n0000000000 65535 f \n`;
  for (let i = 1; i < offsets.length; i += 1) {
    out += `${String(offsets[i]).padStart(10, '0')} 00000 n \n`;
  }
  out += `trailer\n<< /Size ${offsets.length} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return Buffer.from(out, 'utf8');
}

function buildStoredZip(entryName: string, payload: Buffer): Buffer {
  const name = Buffer.from(entryName, 'utf8');
  let crc = 0xffffffff;
  for (const byte of payload) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit += 1) {
      crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
    }
  }
  crc = (crc ^ 0xffffffff) >>> 0;
  const local = Buffer.alloc(30 + name.length);
  local.writeUInt32LE(0x04034b50, 0);
  local.writeUInt16LE(20, 4);
  local.writeUInt16LE(0x0800, 6);
  local.writeUInt32LE(crc, 14);
  local.writeUInt32LE(payload.length, 18);
  local.writeUInt32LE(payload.length, 22);
  local.writeUInt16LE(name.length, 26);
  name.copy(local, 30);

  const central = Buffer.alloc(46 + name.length);
  central.writeUInt32LE(0x02014b50, 0);
  central.writeUInt16LE(20, 4);
  central.writeUInt16LE(20, 6);
  central.writeUInt16LE(0x0800, 8);
  central.writeUInt32LE(crc, 16);
  central.writeUInt32LE(payload.length, 20);
  central.writeUInt32LE(payload.length, 24);
  central.writeUInt16LE(name.length, 28);
  name.copy(central, 46);

  const cdOffset = local.length + payload.length;
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(1, 8);
  eocd.writeUInt16LE(1, 10);
  eocd.writeUInt32LE(central.length, 12);
  eocd.writeUInt32LE(cdOffset, 16);
  return Buffer.concat([local, payload, central, eocd]);
}

test('lazy library view, DAV PDF search, visibility toggle, card citations, backlinks, and 390px layout', async ({
  page,
  browser,
  baseURL,
}) => {
  const base = baseURL ?? '';
  const alice = person('alice-rag25b');
  const bob = person('bob-rag25b');
  await register(base, alice);
  await register(base, bob);
  const aliceApi = await signedIn(base, alice);
  const bobApi = await signedIn(base, bob);
  const errors = watchErrors(page);

  const libraryChunkRequests: string[] = [];
  page.on('request', (req) => {
    const url = req.url();
    if (/LibraryPage|LibraryScreen|CardCitationsDialog|library-[0-9a-f]/i.test(url)) {
      libraryChunkRequests.push(url);
    }
  });
  // A chunk of strings is named by its hash: what loads is read for the library's own words.
  const libraryWords = featureOnlyTexts('lib/features/library');
  const scripts = watchScripts(page);

  try {
    const workspaces = await getJson<Schemas['UserWorkspace'][]>(
      aliceApi,
      '/api/v1/users/me/workspaces',
    );
    const ws = workspaces.find((entry) => entry.kind !== 'personal') ?? workspaces[0];
    if (!ws) throw new Error('expected workspace');
    const wsApi = `/api/v1/w/${ws.id}`;

    const openBoard = await makeBoard(aliceApi, {
      workspaceId: ws.id,
      title: 'Lab Literature Board',
      visibility: 'open',
    });
    const privateBoard = await makeBoard(aliceApi, {
      workspaceId: ws.id,
      title: 'Private Lab Secrets',
      visibility: 'private',
    });
    const openCard = await postJson<Schemas['Card']>(
      aliceApi,
      `${wsApi}/boards/${openBoard.boardId}/cards`,
      { title: 'Shared Experiment Card' },
    );
    const secretCard = await postJson<Schemas['Card']>(
      aliceApi,
      `${wsApi}/boards/${privateBoard.boardId}/cards`,
      { title: 'Classified Private Card' },
    );

    // 1. Plain board route must download ZERO library chunks.
    await page.goto(boardPath(openBoard));
    await signInOnPage(page, alice);
    await expect(page.getByTestId('board-page')).toBeVisible();
    expect(libraryChunkRequests).toEqual([]);
    const onBoard = scripts.length;
    expect(await textsIn(page.request, scripts, libraryWords)).toEqual([]);

    // 2. Upload a real 2-page PDF to Alice's personal WebDAV and wait for live extraction.
    const davTok = await postJson<{ token: string }>(aliceApi, '/api/v1/users/me/dav-tokens', {
      name: 'e2e-zotero',
      scopes: ['dav'],
      orgId: ws.orgId,
    });
    const pdf = buildTwoPagePdf(
      'Introduction to PostgreSQL Document Pipelines',
      'Quantum Retrieval Benchmark with Zero External Search Engines',
    );
    const putResp = await aliceApi.fetch('/dav/personal/pg18-rag-paper.pdf', {
      method: 'PUT',
      headers: {
        Authorization: `Basic ${Buffer.from(`davuser:${davTok.token}`).toString('base64')}`,
        'Content-Type': 'application/pdf',
      },
      data: pdf,
    });
    expect([201, 204]).toContain(putResp.status());

    // Also upload a Zotero ZIP so an indexed `library_items` row exists (P1-3 regression check).
    const zoteroPdf = buildTwoPagePdf(
      'Zotero Indexed Item Page One Content',
      'Zotero Indexed Item Page Two Benchmark',
    );
    const zipPut = await aliceApi.fetch('/dav/personal/E2ET2345.zip', {
      method: 'PUT',
      headers: {
        Authorization: `Basic ${Buffer.from(`davuser:${davTok.token}`).toString('base64')}`,
        'Content-Type': 'application/zip',
      },
      data: buildStoredZip('zotero-paper.pdf', zoteroPdf),
    });
    expect([201, 204]).toContain(zipPut.status());

    await expect
      .poll(
        async () => {
          const [search, items] = await Promise.all([
            getJson<Schemas['PaperSearchResponse']>(
              aliceApi,
              `${wsApi}/library/search?q=Quantum+Retrieval`,
            ),
            getJson<Schemas['LibraryItemListResponse']>(aliceApi, `${wsApi}/library/items`),
          ]);
          const zItem = items.items.find((it) => it.itemKey === 'E2ET2345');
          return search.hits.length > 0 && zItem?.ingestStatus === 'done' && zItem.pageCount === 2;
        },
        { timeout: 25_000, intervals: [500, 1000] },
      )
      .toBe(true);

    // 3. Open Library via sidebar, search page 2 hit, verify <mark> highlight & page reader.
    await page.getByTestId('open-library').click();
    await expect(page.getByTestId('library-screen')).toBeVisible();
    expect(libraryChunkRequests.length).toBeGreaterThan(0);
    // Its words come with the scripts it loads.
    const opened = scripts.slice(onBoard);
    expect((await textsIn(page.request, opened, libraryWords)).length).toBeGreaterThan(0);

    // P1-3: clicking an indexed library_items row loads its pages cleanly (no 400).
    const indexedRow = page.getByTestId('library-item-row').first();
    await expect(indexedRow).toBeVisible();
    await indexedRow.click();
    await expect(page.getByTestId('library-page-block').first()).toBeVisible();
    await expect(page.getByTestId('library-pages-section')).toContainText(
      'Zotero Indexed Item Page One Content',
    );

    await page.getByTestId('library-search-input').fill('Quantum Retrieval');
    await page.getByTestId('library-search-go').click();
    const firstHit = page.getByTestId('library-search-hit').first();
    await expect(firstHit).toBeVisible();
    await expect(firstHit.getByTestId('library-hit-page')).toHaveText('p.2');
    await expect(firstHit.locator('mark').first()).toBeVisible();
    await firstHit.click();
    await expect(page.getByTestId('library-pages-section')).toContainText(
      'Quantum Retrieval Benchmark',
    );

    // Clear search back to item list.
    await page.getByTestId('library-search-input').fill('');
    await page.getByTestId('library-search-go').click();

    // 4. Import .bib via dialog -> private by default -> share with workspace.
    await page.getByTestId('library-open-import').click();
    const importDialog = page.getByTestId('library-import-dialog');
    await expect(importDialog).toBeVisible();
    await importDialog
      .getByTestId('library-import-textarea')
      .fill(
        '@article{vaswani2017,\n  title = {Attention Is All You Need},\n  author = {Vaswani, Ashish},\n  year = {2017},\n  doi = {10.48550/arXiv.1706.03762}\n}\n',
      );
    await importDialog.getByTestId('library-import-submit').click();
    await expect(importDialog.getByTestId('library-import-summary')).toContainText('1');
    await page.keyboard.press('Escape');
    await expect(importDialog).toBeHidden();

    // Private by default: Bob sees 0 items.
    const bobBefore = await getJson<Schemas['LibraryItemListResponse']>(
      bobApi,
      `${wsApi}/library/items`,
    );
    expect(bobBefore.total).toBe(0);

    // Alice selects imported paper, shares it to workspace, and cites it to open card.
    const bibRow = page
      .getByTestId('library-item-row')
      .filter({ hasText: 'Attention Is All You Need' });
    await expect(bibRow).toBeVisible();
    await bibRow.click();
    await expect(page.getByTestId('library-detail-title')).toHaveText('Attention Is All You Need');
    await page.getByTestId('library-visibility-toggle').click();
    await expect(page.getByTestId('library-detail-visibility')).toContainText('Shared');

    // Cite to open card via UI form.
    await page.getByTestId('library-cite-toggle').click();
    await page.getByTestId('library-cite-board').selectOption(openBoard.boardId);
    await expect(page.getByTestId('library-cite-card')).toHaveValue(openCard.id);
    await page.getByTestId('library-cite-page').fill('4');
    await page.getByTestId('library-cite-quote').fill('Scaled dot-product attention');
    await page.getByTestId('library-cite-submit').click();
    await expect(page.getByTestId('library-cite-status')).toBeVisible();

    // Also cite the same paper on Alice's private board card (Bob must NEVER see this backlink).
    const aliceItems = await getJson<Schemas['LibraryItemListResponse']>(
      aliceApi,
      `${wsApi}/library/items`,
    );
    const attn = aliceItems.items.find((it) => it.title === 'Attention Is All You Need');
    if (!attn) throw new Error('imported item missing');
    await postJson<Schemas['PaperCitationView']>(
      aliceApi,
      `${wsApi}/cards/${secretCard.id}/citations`,
      {
        ownerId: attn.ownerId,
        libraryId: attn.libraryId,
        itemKey: attn.itemKey,
        page: 7,
        quote: 'Classified secret quote',
      },
    );

    // Alice refreshes selection -> sees 2 backlinks (open + private).
    await bibRow.click();
    await expect(page.getByTestId('library-backlink-item')).toHaveCount(2);

    // 5. Verify 390px mobile layout has zero horizontal overflow & back button works.
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.getByTestId('library-detail-back')).toBeVisible();
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth > document.documentElement.clientWidth,
    );
    expect(overflow).toBe(false);
    await page.getByTestId('library-detail-back').click();
    await expect(page.getByTestId('library-list-pane')).toBeVisible();

    // 6. Second user (Bob) sees shared paper, sees ONLY 1 backlink (open card, NEVER private card),
    //    clicks backlink -> lands on card -> opens Card Citations Dialog and sees the citation!
    const bobCtx = await browser.newContext({ baseURL: base, locale: 'en-US', timezoneId: 'UTC' });
    const bobPage = await bobCtx.newPage();
    try {
      await bobPage.goto(`/w/${ws.id}/library`);
      await signInOnPage(bobPage, bob);
      await expect(bobPage.getByTestId('library-screen')).toBeVisible();
      const bobItem = bobPage
        .getByTestId('library-item-row')
        .filter({ hasText: 'Attention Is All You Need' });
      await expect(bobItem).toBeVisible();
      await bobItem.click();
      const bobBacklinks = bobPage.getByTestId('library-backlink-item');
      await expect(bobBacklinks).toHaveCount(1);
      await expect(bobBacklinks.first()).toContainText('Shared Experiment Card');
      await expect(bobPage.getByTestId('library-backlinks-section')).not.toContainText(
        'Classified Private Card',
      );
      await bobBacklinks.first().click();
      await expect(bobPage.getByTestId('card-citations-open')).toBeVisible();
      await bobPage.getByTestId('card-citations-open').click();
      const citeDialog = bobPage.getByTestId('card-citations-dialog');
      await expect(citeDialog).toBeVisible();
      await expect(citeDialog.getByTestId('card-citation-item')).toHaveCount(1);
      await expect(citeDialog).toContainText('Attention Is All You Need');
    } finally {
      await bobCtx.close();
    }

    expect(errors).toEqual([]);
  } finally {
    await aliceApi.dispose();
    await bobApi.dispose();
  }
});
