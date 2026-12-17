/**
 * UI coverage for the lazy wiki revision and starter template components:
 *   1. `WikiRevisionsDialog`: line-by-line Markdown diff, 1-click non-destructive
 *      restore, immutable SHA-256 ELN sealing, verification badge, PI counter-sign
 *      separation, receipt download, and `403 plan_limit` copy.
 *   2. `StarterTemplatesSection`: atomic EDU/IRB/TEAM creation and personal-space
 *      IRB disablement.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { Schemas } from '$lib/api/convert.ts';
import type { Http } from '$lib/api/http.ts';
import { ServerStarterTemplates } from '$lib/api/starter-templates.ts';
import { ServerWikiRevisions } from '$lib/api/wiki-revisions.ts';
import { VersionsReading, type VersionsSource } from '$lib/features/card/body-versions.svelte.ts';
import WikiRevisionsDialog from '$lib/features/card/wiki-revisions/WikiRevisionsDialog.svelte';
import StarterTemplatesSection from '$lib/features/shell/StarterTemplatesSection.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { Container } from '$lib/logic/wire.ts';
import { BackendError } from '$lib/state/backend.ts';
import type { BodyVersion } from '$lib/state/body-versions.ts';
import type {
  StarterTemplateCreated,
  StarterTemplates,
  WikiRevisionDiff,
  WikiRevisions,
  WikiRevisionSeal,
} from '$lib/state/wiki-revisions-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { doc, paragraph, text } from '../support/body-docs.ts';

afterEach(() => {
  cleanup();
  localStorage.clear();
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

const AUTHOR_ID = '01950000-0000-7000-8000-000000000001';
const PI_ID = '01950000-0000-7000-8000-000000000002';
const DIGEST = 'a'.repeat(64);

function sampleVersions(): BodyVersion[] {
  return [
    {
      version: 2,
      keptAt: 1_730_000_200_000,
      editors: [AUTHOR_ID],
      isCurrent: true,
      cause: 'manual',
    },
    {
      version: 1,
      keptAt: 1_730_000_100_000,
      editors: [AUTHOR_ID],
      isCurrent: false,
      cause: 'auto',
    },
  ];
}

function makeDiff(): WikiRevisionDiff {
  return {
    fromVersion: 1,
    toVersion: 2,
    addedLines: 1,
    removedLines: 1,
    truncated: false,
    hunks: [
      {
        fromStart: 1,
        fromCount: 1,
        toStart: 1,
        toCount: 1,
        lines: [
          { kind: 'removed', fromLine: 1, toLine: null, text: 'Initial protocol draft' },
          {
            kind: 'added',
            fromLine: null,
            toLine: 1,
            text: 'Revised protocol with HPLC calibration',
          },
        ],
      },
    ],
  };
}

function makeSeal(withSignOff = false): WikiRevisionSeal {
  return {
    id: '01950000-0000-7000-8000-000000000099',
    wikiId: 'wiki-1',
    pageId: 'page-1',
    version: 2,
    contentSha256: DIGEST,
    attachments: [
      { name: 'run.csv', fileId: 'file-1', fileVersion: 1, blobId: null, sha256: 'b'.repeat(64) },
    ],
    sealedBy: AUTHOR_ID,
    sealedAt: 1_730_000_300_000,
    note: 'HPLC run #42',
    signOffs: withSignOff
      ? [
          {
            id: '01950000-0000-7000-8000-000000000100',
            reviewerId: PI_ID,
            signedAt: 1_730_000_400_000,
            note: 'Verified by PI',
          },
        ]
      : [],
  };
}

function makeReading(
  workspace: Workspace,
  onRestore: (version: number) => Promise<void>,
): VersionsReading {
  const list = sampleVersions();
  const source: VersionsSource = {
    workspace,
    ownerId: 'wiki-1',
    itemId: 'page-1',
    versions: {
      list: () => Promise.resolve(list),
      read: (_owner, _item, version) => {
        const entry = list.find((v) => v.version === version) ?? list[0];
        if (!entry) throw new Error('missing version');
        return Promise.resolve({
          ...entry,
          body: doc(paragraph(text(`v${String(version)} body`))),
        });
      },
      keep: () => {
        const newest = list[0];
        if (!newest) throw new Error('missing version');
        return Promise.resolve({ outcome: 'kept' as const, version: newest });
      },
      restore: async (_owner, _item, version) => {
        await onRestore(version);
        return {};
      },
    },
    settle: () => Promise.resolve(),
    writable: () => true,
    opening: () => false,
    current: () => Promise.resolve(doc(paragraph(text('v2 body')))),
  };
  return new VersionsReading(source);
}

function makeWorkspaceStub(
  currentUserId: string,
  wikiRevisions: WikiRevisions,
  starterTemplates?: StarterTemplates,
  onReceive?: (c: Container) => void,
): Workspace {
  const names: Record<string, string> = { [AUTHOR_ID]: 'Dr. Kim', [PI_ID]: 'Prof. Park' };
  return {
    info: { id: 'ws-1' },
    locale: 'en',
    regional: { timeZone: 'UTC', hourCycle: 'h23' },
    me: { id: currentUserId },
    userName: (id: string) => names[id] ?? id,
    learnUsers: () => Promise.resolve(),
    report: vi.fn(),
    receiveContainer: (c: Container) => {
      onReceive?.(c);
    },
    backend: {
      wikiRevisions: () => Promise.resolve(wikiRevisions),
      starterTemplates: starterTemplates ? () => Promise.resolve(starterTemplates) : undefined,
    },
  } as unknown as Workspace;
}

describe('WikiRevisionsDialog (diff, restore, ELN seal & PI sign-off)', () => {
  it('renders unified line diff hunks and restores an older revision non-destructively', async () => {
    const restoreSpy = vi.fn<(version: number) => Promise<void>>().mockResolvedValue(undefined);
    const api: WikiRevisions = {
      diff: vi.fn().mockResolvedValue(makeDiff()),
      listSeals: vi.fn().mockResolvedValue([]),
      seal: vi.fn(),
      verifySeal: vi.fn(),
      counterSign: vi.fn(),
      downloadReceipt: vi.fn(),
    };
    const workspace = makeWorkspaceStub(AUTHOR_ID, api);
    const reading = makeReading(workspace, restoreSpy);

    const view = render(WikiRevisionsDialog, {
      props: {
        open: true,
        reading,
        container: { workspace, canEdit: true },
        wikiId: 'wiki-1',
        pageId: 'page-1',
      },
    });

    await waitFor(() => {
      expect(screen.getAllByTestId('body-version-cause')).toHaveLength(2);
    });
    const rows = screen.getAllByTestId('body-version-cause');
    expect(rows[0]).toHaveTextContent(m.card_version_cause_manual());
    expect(rows[1]).toHaveTextContent(m.card_version_cause_auto());

    const v2Button = screen.getByTestId('body-versions-list').querySelector('[data-version="2"]');
    if (!(v2Button instanceof HTMLButtonElement)) throw new Error('missing v2 button');
    await fireEvent.click(v2Button);
    // A chosen version is read first; its line diff is one tab away.
    expect(await screen.findByTestId('wiki-rev-tab-preview')).toHaveAttribute(
      'aria-selected',
      'true',
    );
    await fireEvent.click(screen.getByTestId('wiki-rev-tab-diff'));

    await waitFor(() => {
      expect(screen.getByTestId('wiki-diff-hunks')).toBeInTheDocument();
    });
    expect(screen.getByTestId('wiki-diff-stats')).toHaveTextContent('+1 / -1');
    expect(screen.getByText('Initial protocol draft')).toBeInTheDocument();
    expect(screen.getByText('Revised protocol with HPLC calibration')).toBeInTheDocument();

    // Select v1 (older) and restore it via confirm dialog.
    const v1Button = screen.getByTestId('body-versions-list').querySelector('[data-version="1"]');
    if (!(v1Button instanceof HTMLButtonElement)) throw new Error('missing v1 button');
    await fireEvent.click(v1Button);
    await waitFor(() => {
      expect(screen.getByTestId('body-version-restore')).toBeInTheDocument();
    });
    await fireEvent.click(screen.getByTestId('body-version-restore'));
    const confirmBtn = await screen.findByRole('button', {
      name: m.card_version_restore_confirm(),
    });
    await fireEvent.click(confirmBtn);
    await waitFor(() => {
      expect(restoreSpy).toHaveBeenCalledWith(1);
    });
    view.unmount();
  });

  it('seals a revision with SHA-256, verifies digest, enforces author separation, and allows PI sign-off', async () => {
    const sealed = makeSeal(false);
    const signed = makeSeal(true);
    const api: WikiRevisions = {
      diff: vi.fn().mockResolvedValue(makeDiff()),
      listSeals: vi.fn().mockResolvedValue([]),
      seal: vi.fn().mockResolvedValue(sealed),
      verifySeal: vi.fn().mockResolvedValue({
        verified: true,
        expectedSha256: DIGEST,
        computedSha256: DIGEST,
        sealedAtRfc3339: '2026-12-07T00:00:00.000Z',
        attachmentCount: 1,
      }),
      counterSign: vi.fn().mockResolvedValue(signed),
      downloadReceipt: vi.fn().mockResolvedValue({
        bytes: new Blob(['<html>receipt</html>'], { type: 'text/html' }),
        name: 'seal-v2.html',
      }),
    };

    const authorWs = makeWorkspaceStub(AUTHOR_ID, api);
    const reading = makeReading(authorWs, () => Promise.resolve());
    const authorView = render(WikiRevisionsDialog, {
      props: {
        open: true,
        reading,
        container: { workspace: authorWs, canEdit: true },
        wikiId: 'wiki-1',
        pageId: 'page-1',
      },
    });

    await waitFor(() => {
      expect(screen.getByTestId('body-versions-list')).toBeInTheDocument();
    });
    const v2Button = screen.getByTestId('body-versions-list').querySelector('[data-version="2"]');
    if (!(v2Button instanceof HTMLButtonElement)) throw new Error('missing v2 button');
    await fireEvent.click(v2Button);
    await fireEvent.click(await screen.findByTestId('wiki-rev-tab-seal'));

    const noteInput = await screen.findByTestId('wiki-seal-note-input');
    await fireEvent.input(noteInput, { target: { value: 'HPLC run #42' } });
    await fireEvent.click(screen.getByTestId('wiki-seal-submit'));

    await waitFor(() => {
      expect(screen.getByTestId('wiki-seal-digest')).toHaveTextContent(DIGEST);
      expect(screen.getByTestId('wiki-seal-verified-badge')).toHaveAttribute(
        'data-verified',
        'true',
      );
    });
    // Sealing author sees separation hint instead of sign-off button.
    expect(screen.getByTestId('wiki-seal-self-hint')).toBeInTheDocument();
    expect(screen.queryByTestId('wiki-signoff-submit')).toBeNull();
    authorView.unmount();

    // Distinct PI reviewer sees the existing seal and counter-signs it.
    const piApi: WikiRevisions = { ...api, listSeals: vi.fn().mockResolvedValue([sealed]) };
    const piWs = makeWorkspaceStub(PI_ID, piApi);
    const piReading = makeReading(piWs, () => Promise.resolve());
    const piView = render(WikiRevisionsDialog, {
      props: {
        open: true,
        reading: piReading,
        container: { workspace: piWs, canEdit: true },
        wikiId: 'wiki-1',
        pageId: 'page-1',
      },
    });

    await waitFor(() => {
      expect(screen.getByTestId('body-versions-list')).toBeInTheDocument();
    });
    const piV2 = screen.getByTestId('body-versions-list').querySelector('[data-version="2"]');
    if (!(piV2 instanceof HTMLButtonElement)) throw new Error('missing pi v2 button');
    await fireEvent.click(piV2);
    await fireEvent.click(await screen.findByTestId('wiki-rev-tab-seal'));

    const piInput = await screen.findByTestId('wiki-signoff-note-input');
    await fireEvent.input(piInput, { target: { value: 'Verified by PI' } });
    await fireEvent.click(screen.getByTestId('wiki-signoff-submit'));

    await waitFor(() => {
      expect(screen.getByTestId('wiki-seal-signoff-row')).toHaveTextContent('Prof. Park');
      expect(screen.getByTestId('wiki-seal-signoff-row')).toHaveTextContent('Verified by PI');
    });
    piView.unmount();
  });

  it('surfaces localized plan-limit guidance when can_seal_revisions returns 403 plan_limit', async () => {
    const api: WikiRevisions = {
      diff: vi.fn().mockResolvedValue(makeDiff()),
      listSeals: vi.fn().mockResolvedValue([]),
      seal: vi.fn().mockRejectedValue(new BackendError(403, { reason: 'plan_limit' })),
      verifySeal: vi.fn(),
      counterSign: vi.fn(),
      downloadReceipt: vi.fn(),
    };
    const ws = makeWorkspaceStub(AUTHOR_ID, api);
    const view = render(WikiRevisionsDialog, {
      props: {
        open: true,
        reading: makeReading(ws, () => Promise.resolve()),
        container: { workspace: ws, canEdit: true },
        wikiId: 'wiki-1',
        pageId: 'page-1',
      },
    });
    await waitFor(() => {
      expect(screen.getByTestId('body-versions-list')).toBeInTheDocument();
    });
    const v2 = screen.getByTestId('body-versions-list').querySelector('[data-version="2"]');
    if (!(v2 instanceof HTMLButtonElement)) throw new Error('missing v2');
    await fireEvent.click(v2);
    await fireEvent.click(await screen.findByTestId('wiki-rev-tab-seal'));
    await fireEvent.click(await screen.findByTestId('wiki-seal-submit'));
    await waitFor(() => {
      expect(screen.getByTestId('wiki-seal-error')).toHaveTextContent(
        m.wiki_rev_seal_plan_required(),
      );
    });
    view.unmount();
  });
});

describe('wiki revision seals that fail to load or verify', () => {
  it('says so, and reads them again when asked', async () => {
    const sealed = makeSeal(false);
    const api: WikiRevisions = {
      diff: vi.fn().mockResolvedValue(makeDiff()),
      listSeals: vi
        .fn()
        .mockRejectedValueOnce(new BackendError(503, {}))
        .mockResolvedValue([sealed]),
      seal: vi.fn(),
      verifySeal: vi.fn().mockRejectedValueOnce(new BackendError(503, {})).mockResolvedValue({
        verified: true,
        expectedSha256: DIGEST,
        computedSha256: DIGEST,
        sealedAtRfc3339: '2026-12-07T00:00:00.000Z',
        attachmentCount: 1,
      }),
      counterSign: vi.fn(),
      downloadReceipt: vi.fn(),
    };
    const ws = makeWorkspaceStub(PI_ID, api);
    const view = render(WikiRevisionsDialog, {
      props: {
        open: true,
        reading: makeReading(ws, () => Promise.resolve()),
        container: { workspace: ws, canEdit: true },
        wikiId: 'wiki-1',
        pageId: 'page-1',
      },
    });
    expect(await screen.findByTestId('wiki-seals-failed')).toHaveTextContent(
      m.wiki_rev_seals_failed(),
    );
    expect(screen.queryByTestId('wiki-version-sealed-badge')).toBeNull();
    await fireEvent.click(screen.getByRole('button', { name: m.app_retry() }));
    await screen.findByTestId('wiki-version-sealed-badge');
    expect(screen.queryByTestId('wiki-seals-failed')).toBeNull();

    const v2 = screen.getByTestId('body-versions-list').querySelector('[data-version="2"]');
    if (!(v2 instanceof HTMLButtonElement)) throw new Error('missing v2');
    await fireEvent.click(v2);
    await fireEvent.click(await screen.findByTestId('wiki-rev-tab-seal'));
    expect(await screen.findByTestId('wiki-seal-verify-failed')).toHaveTextContent(
      m.wiki_rev_verify_error(),
    );
    await fireEvent.click(screen.getByTestId('wiki-seal-reverify'));
    await waitFor(() => {
      expect(screen.getByTestId('wiki-seal-verified-badge')).toHaveAttribute(
        'data-verified',
        'true',
      );
    });
    view.unmount();
  });
});

describe('the server clients of seals and starter templates', () => {
  it('reads every seal of a page, a hundred at a time below the last', async () => {
    const seal = (version: number): Schemas['WikiRevisionSeal'] => ({ ...makeSeal(), version });
    const pages = [
      Array.from({ length: 100 }, (_, at) => seal(250 - at)),
      Array.from({ length: 100 }, (_, at) => seal(150 - at)),
      [],
    ];
    const ask = vi.fn((..._asked: unknown[]) => Promise.resolve(pages.shift()));
    type Ask = ConstructorParameters<typeof ServerWikiRevisions>[0];
    const client = new ServerWikiRevisions(ask as unknown as Ask, vi.fn());
    const seals = await client.listSeals('wiki-1', 'page-1');
    expect(seals.map((s) => s.version)).toEqual(Array.from({ length: 200 }, (_, at) => 250 - at));
    expect(ask.mock.calls.map((call) => call[2])).toEqual([
      { query: { before: undefined, limit: 100 } },
      { query: { before: 151, limit: 100 } },
      { query: { before: 51, limit: 100 } },
    ]);
  });

  it('takes the IRB form a starter template made as the web keeps a form', async () => {
    const form: Schemas['BoardForm'] = {
      id: 'form-1',
      boardId: 'board-1',
      token: 'token',
      title: 'Screening',
      description: '',
      enabled: false,
      submitLabel: '',
      thankYouMessage: '',
      titleFieldLabel: '',
      fields: [],
      defaultProperties: {},
      consentRequired: true,
      consentText: 'I agree to take part.',
      assignmentCounts: { first: 2 },
      submissionCount: 0,
      createdBy: AUTHOR_ID,
      createdAt: 1,
      updatedAt: 1,
    };
    const http = {
      request: vi.fn().mockResolvedValue({ preset: 'irb_recruitment', containers: [], form }),
    } as unknown as Http;
    const made = await new ServerStarterTemplates(http, vi.fn()).create('ws-1', 'irb_recruitment');
    expect(made.form).toMatchObject({ enabled: false, assignmentCounts: { first: 2 } });
  });
});

describe('StarterTemplatesSection (EDU / IRB / TEAM)', () => {
  it('creates an atomic starter kit and registers every returned container', async () => {
    const primary = { id: 'board-1', kind: 'board', title: 'IRB Screening' } as Container;
    const wiki = { id: 'wiki-1', kind: 'wiki', title: 'IRB Protocol' } as Container;
    const created: StarterTemplateCreated = {
      preset: 'irb_recruitment',
      containers: [primary, wiki],
      form: null,
    };
    const createSpy = vi.fn().mockResolvedValue(created);
    const starterApi: StarterTemplates = { create: createSpy };
    const received: Container[] = [];
    const onCreated = vi.fn();
    const workspace = makeWorkspaceStub(AUTHOR_ID, {} as WikiRevisions, starterApi, (c) => {
      received.push(c);
    });

    const view = render(StarterTemplatesSection, {
      props: { workspace, alone: false, visibility: 'open', onCreated },
    });
    await fireEvent.click(screen.getByTestId('create-starter-irb_recruitment'));
    await waitFor(() => {
      expect(onCreated).toHaveBeenCalledWith(primary, 0);
    });
    expect(received).toEqual([primary, wiki]);
    expect(createSpy).toHaveBeenCalledWith('ws-1', 'irb_recruitment', 'open');
    view.unmount();
  });

  it('disables IRB recruitment in personal spaces while keeping EDU and TEAM enabled', () => {
    const starterApi: StarterTemplates = { create: vi.fn() };
    const workspace = makeWorkspaceStub(AUTHOR_ID, {} as WikiRevisions, starterApi);
    const view = render(StarterTemplatesSection, {
      props: { workspace, alone: true, visibility: 'private', onCreated: vi.fn() },
    });
    expect(screen.getByTestId('create-starter-irb_recruitment')).toBeDisabled();
    expect(screen.getByTestId('create-starter-edu_lab_seminar')).not.toBeDisabled();
    expect(screen.getByTestId('create-starter-team_project')).not.toBeDisabled();
    expect(screen.getByText(m.starter_tpl_irb_shared_only())).toBeInTheDocument();
    view.unmount();
  });

  it('captures session and visibility synchronously before awaiting the starterTemplates loader', async () => {
    const primary = { id: 'board-cap', kind: 'board', title: 'Team Project' } as Container;
    const created: StarterTemplateCreated = {
      preset: 'team_project',
      containers: [primary],
      form: null,
    };
    const createSpy = vi.fn().mockResolvedValue(created);
    let resolveLoader: ((api: StarterTemplates) => void) | undefined;
    const workspace = {
      info: { id: 'ws-1' },
      receiveContainer: vi.fn(),
      backend: {
        starterTemplates: () =>
          new Promise<StarterTemplates>((resolve) => {
            resolveLoader = resolve;
          }),
      },
    } as unknown as Workspace;
    const onCreated = vi.fn();

    const view = render(StarterTemplatesSection, {
      props: { workspace, alone: false, visibility: 'open', session: 3, onCreated },
    });
    await fireEvent.click(screen.getByTestId('create-starter-team_project'));
    await view.rerender({ visibility: 'private', session: 4 });
    if (!resolveLoader) throw new Error('expected deferred starterTemplates loader');
    resolveLoader({ create: createSpy });

    await waitFor(() => {
      expect(onCreated).toHaveBeenCalledWith(primary, 3);
    });
    expect(createSpy).toHaveBeenCalledWith('ws-1', 'team_project', 'open');
    view.unmount();
  });
});
