/**
 * UI tests for `WorkspaceAiDialog.svelte`: unconfigured calm empty state,
 * non-diary scope chips, grounded Markdown answer with clickable `[1]` citation
 * chips, expandable `<ol>` source cards, and 1-click navigation; and of an answer saved as
 * a wiki page (`briefing-page.ts`, `SaveBriefing.svelte`).
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { validateDoc } from '$lib/editor/schema.ts';
import { briefingBody, type AnswerSource } from '$lib/features/ai/briefing-page.ts';
import SaveBriefing from '$lib/features/ai/SaveBriefing.svelte';
import WorkspaceAiDialog from '$lib/features/ai/WorkspaceAiDialog.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import type {
  Assistant,
  WorkspaceAiAskInput,
  WorkspaceAiAskResult,
  WorkspaceAiCitation,
  WorkspaceAiPaper,
} from '$lib/state/assistant.ts';
import type { MyContainerPermissions } from '$lib/state/authority-types.ts';
import { BackendError } from '$lib/state/backend.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

import { setup } from '../../state/support.ts';

afterEach(cleanup);

function makeWorkspace(aiEnabled: boolean, askSpy?: Assistant['askWorkspace']) {
  const { world, readerId } = seedWorld([]);
  world.aiEnabled = aiEnabled;
  const backend = new MemoryBackend(world, readerId);
  if (askSpy && backend.assistant) {
    backend.assistant.askWorkspace = askSpy;
  }
  const workspace = new Workspace({ backend, locale: () => 'ko' });
  workspace.status = 'ready';
  workspace.workspaces = [{ id: world.workspace.id, title: 'Acme', role: 'admin', kind: 'shared' }];
  workspace.info = { id: world.workspace.id, title: 'Acme', role: 'admin', kind: 'shared' };
  const baseMeta = {
    workspaceId: world.workspace.id,
    icon: '',
    description: '',
    showDescription: false,
    minimumRole: 'editor' as const,
    isTemplate: false,
    templateVersion: 0,
    cardProperties: [],
    properties: {},
    createdBy: readerId,
    modifiedBy: readerId,
    createdAt: 1,
    updatedAt: 1,
  };
  workspace.containers = [
    { ...baseMeta, id: 'b-open', kind: 'board', title: '릴리스 보드', visibility: 'open' },
    { ...baseMeta, id: 'w-open', kind: 'wiki', title: '운영 위키', visibility: 'open' },
    {
      ...baseMeta,
      id: 'd-secret',
      kind: 'diary',
      title: '개인 일기',
      visibility: 'private',
      minimumRole: 'admin',
    },
  ];
  return { workspace };
}

function renderDialog(workspace: Workspace) {
  render(WorkspaceAiDialog, {
    props: {
      open: true,
      workspace,
      hrefOf: () => '#',
      onJump: vi.fn(),
      onSaved: vi.fn(),
      returnTo: () => undefined,
    },
  });
}

/** Runs `body` where `crypto.randomUUID` is missing, as on plain HTTP. */
async function withoutRandomUuid(body: () => Promise<void>): Promise<void> {
  const own = Object.getOwnPropertyDescriptor(crypto, 'randomUUID');
  Object.defineProperty(crypto, 'randomUUID', { value: undefined, configurable: true });
  try {
    await body();
  } finally {
    if (own) Object.defineProperty(crypto, 'randomUUID', own);
    else Reflect.deleteProperty(crypto, 'randomUUID');
  }
}

describe('WorkspaceAiDialog', () => {
  it('asks and starts over on plain HTTP, where crypto.randomUUID is missing', async () => {
    const askSpy = vi.fn((_wsId: string, _input: WorkspaceAiAskInput) =>
      Promise.resolve<WorkspaceAiAskResult>({
        answerMarkdown: '없습니다.',
        citations: [],
        papers: [],
        model: 'claude-opus-5-5',
        provider: 'anthropic',
        truncated: false,
      }),
    );
    const { workspace } = makeWorkspace(true, askSpy);
    await withoutRandomUuid(async () => {
      renderDialog(workspace);
      const field = await screen.findByTestId('workspace-ai-input');
      await fireEvent.input(field, { target: { value: '배포 일정' } });
      await fireEvent.keyDown(field, { key: 'Enter' });
      await fireEvent.click(await screen.findByRole('button', { name: m.ai_qa_clear() }));
      await fireEvent.input(field, { target: { value: '회의 일정' } });
      await fireEvent.keyDown(field, { key: 'Enter' });
      await waitFor(() => {
        expect(askSpy).toHaveBeenCalledTimes(2);
      });
      const [first, second] = askSpy.mock.calls.map(([, input]) => input.conversationId);
      expect(first).toMatch(/^[A-Za-z0-9_-]{1,64}$/);
      expect(second).toMatch(/^[A-Za-z0-9_-]{1,64}$/);
      expect(second).not.toBe(first);
    });
  });

  it('asks once while an ask is under way, however often Enter is pressed', async () => {
    const askSpy = vi.fn(
      (_wsId: string, _input: WorkspaceAiAskInput) =>
        new Promise<WorkspaceAiAskResult>(() => undefined),
    );
    const { workspace } = makeWorkspace(true, askSpy);
    renderDialog(workspace);
    const field = await screen.findByTestId('workspace-ai-input');
    await fireEvent.input(field, { target: { value: '배포 일정' } });
    await fireEvent.keyDown(field, { key: 'Enter' });
    await fireEvent.keyDown(field, { key: 'Enter', repeat: true });
    await fireEvent.keyDown(field, { key: 'Enter' });
    await screen.findByTestId('workspace-ai-loading');
    expect(askSpy).toHaveBeenCalledTimes(1);
  });

  it('stops the ask of a workspace left, and starts the next one empty', async () => {
    const signals: AbortSignal[] = [];
    const askSpy = vi.fn(
      (_wsId: string, _input: WorkspaceAiAskInput, signal?: AbortSignal) =>
        new Promise<WorkspaceAiAskResult>(() => {
          if (signal) signals.push(signal);
        }),
    );
    const { workspace } = makeWorkspace(true, askSpy);
    renderDialog(workspace);
    const field = await screen.findByTestId('workspace-ai-input');
    await fireEvent.input(field, { target: { value: '배포 일정' } });
    await fireEvent.keyDown(field, { key: 'Enter' });
    await screen.findByTestId('workspace-ai-loading');
    expect(signals.map((signal) => signal.aborted)).toEqual([false]);

    const left = workspace.info;
    workspace.info = { id: 'other-workspace', title: 'Other', role: 'admin', kind: 'shared' };
    await waitFor(() => {
      expect(signals.map((signal) => signal.aborted)).toEqual([true]);
    });
    expect(screen.queryByTestId('workspace-ai-loading')).toBeNull();
    // Back in the first workspace, the question asked there before is a new one.
    workspace.info = left;
    expect(await screen.findByTestId('workspace-ai-input')).toHaveValue('');
    expect(askSpy).toHaveBeenCalledTimes(1);
  });

  it('lets a picked container go when its kind is no longer asked about', async () => {
    const askSpy = vi.fn((_wsId: string, _input: WorkspaceAiAskInput) =>
      Promise.reject(new BackendError(503, { reason: 'search_unavailable' })),
    );
    const { workspace } = makeWorkspace(true, askSpy);
    renderDialog(workspace);
    const scope = await screen.findByTestId('workspace-ai-scope');
    const boardChip = scope.querySelector('[data-scope-id="b-open"]');
    if (boardChip) await fireEvent.click(boardChip);
    const wikis = screen.getByTestId('workspace-ai-kinds').querySelector('[data-kind="wiki"]');
    if (wikis) await fireEvent.click(wikis);
    expect(scope.querySelector('[data-scope-id="b-open"]')).toBeNull();
    expect(scope.querySelector('[data-scope="all"]')?.getAttribute('aria-pressed')).toBe('true');

    await fireEvent.input(screen.getByTestId('workspace-ai-input'), {
      target: { value: '운영 절차' },
    });
    await fireEvent.click(screen.getByTestId('workspace-ai-submit'));
    await waitFor(() => {
      expect(askSpy).toHaveBeenCalledTimes(1);
    });
    expect(askSpy.mock.calls[0]?.[1]).not.toHaveProperty('scopeContainerIds');
    expect(askSpy.mock.calls[0]?.[1]).toMatchObject({ includeKinds: ['wiki'] });
    // A reading cut off at its time says to narrow the scope, not that nothing came.
    const problem = await screen.findByTestId('workspace-ai-problem');
    expect(problem.textContent.trim()).toBe(m.ai_qa_search_too_large());
  });

  it('shows a calm unconfigured state when AI is unavailable for the organization', async () => {
    const { workspace } = makeWorkspace(false);
    render(WorkspaceAiDialog, {
      props: {
        open: true,
        workspace,
        hrefOf: () => '#',
        onJump: vi.fn(),
        onSaved: vi.fn(),
        returnTo: () => undefined,
      },
    });
    await screen.findByTestId('workspace-ai-unconfigured');
    expect(screen.queryByTestId('workspace-ai-input')).toBeNull();
  });

  it("says in the reader's words that no document matched, with no answer to copy", async () => {
    const askSpy = vi.fn((_wsId: string, _input: WorkspaceAiAskInput) =>
      Promise.resolve({
        answerMarkdown: '',
        citations: [],
        papers: [],
        model: 'claude-opus-5-5',
        provider: 'anthropic',
        truncated: false,
      }),
    );
    const { workspace } = makeWorkspace(true, askSpy);
    render(WorkspaceAiDialog, {
      props: {
        open: true,
        workspace,
        hrefOf: () => '#',
        onJump: vi.fn(),
        onSaved: vi.fn(),
        returnTo: () => undefined,
      },
    });
    await fireEvent.input(await screen.findByTestId('workspace-ai-input'), {
      target: { value: '없는 이야기' },
    });
    await fireEvent.click(screen.getByTestId('workspace-ai-submit'));
    const none = await screen.findByTestId('workspace-ai-no-match');
    expect(none.textContent.trim()).toBe(m.ai_qa_no_match());
    expect(screen.queryByTestId('ai-qa-answer')).toBeNull();
    expect(screen.queryByTestId('workspace-ai-copy')).toBeNull();
  });

  it('excludes diary containers from scope chips, cites answers, expands sources, and jumps', async () => {
    const citation: WorkspaceAiCitation = {
      index: 1,
      blockId: 'card-1',
      containerId: 'b-open',
      containerKind: 'board',
      containerTitle: '릴리스 보드',
      title: '배포 일정',
      excerpt: '5월 14일 목요일에 스테이징 배포를 진행합니다.',
    };
    const paper: WorkspaceAiPaper = {
      index: 2,
      citekey: 'kim2026',
      title: 'Release trains',
      ownerId: 'o',
      libraryId: 'l',
      itemKey: 'k',
      excerpt: 'Trains leave on time.',
    };
    const askSpy = vi.fn((_wsId: string, _input: WorkspaceAiAskInput) =>
      Promise.resolve({
        answerMarkdown: '스테이징 배포는 **5월 14일**입니다 [1] [2].',
        citations: [citation],
        papers: [paper],
        model: 'claude-opus-5-5',
        provider: 'anthropic',
        truncated: false,
      }),
    );
    const onJump = vi.fn();
    const { workspace } = makeWorkspace(true, askSpy);
    const permissions = vi.spyOn(workspace.backend, 'myPermissions');
    permissions.mockImplementation((id) =>
      Promise.resolve({ canEdit: id === 'w-open' } as MyContainerPermissions),
    );

    render(WorkspaceAiDialog, {
      props: {
        open: true,
        workspace,
        hrefOf: (source: AnswerSource) => `/${source.of}`,
        onJump,
        onSaved: vi.fn(),
        returnTo: () => undefined,
      },
    });

    const scope = await screen.findByTestId('workspace-ai-scope');
    expect(scope.querySelector('[data-scope-id="b-open"]')).not.toBeNull();
    expect(scope.querySelector('[data-scope-id="w-open"]')).not.toBeNull();
    expect(scope.querySelector('[data-scope-id="d-secret"]')).toBeNull();

    const boardChip = scope.querySelector('[data-scope-id="b-open"]');
    expect(boardChip).not.toBeNull();
    if (boardChip) await fireEvent.click(boardChip);
    await fireEvent.input(screen.getByTestId('workspace-ai-input'), {
      target: { value: '배포 일정 알려줘' },
    });
    await fireEvent.click(screen.getByTestId('workspace-ai-submit'));

    await waitFor(() => {
      expect(askSpy).toHaveBeenCalledTimes(1);
    });
    expect(askSpy.mock.calls[0]?.[1]).toMatchObject({
      question: '배포 일정 알려줘',
      scopeContainerIds: ['b-open'],
    });

    const citeButton = await screen.findByTestId('ai-qa-cite-1');
    expect(citeButton.textContent.trim()).toBe('[[배포 일정]]');
    expect(screen.getByTestId('ai-qa-cite-2').textContent.trim()).toBe('[@kim2026]');
    expect(screen.getByTestId('ai-qa-jump-2')).toHaveAttribute('href', '/paper');
    expect(screen.queryByTestId('ai-qa-excerpt-1')).toBeNull();
    await fireEvent.click(citeButton);
    expect((await screen.findByTestId('ai-qa-excerpt-1')).textContent).toContain('5월 14일');

    // Only a wiki is asked about for saving, and the diary never is.
    await fireEvent.click(await screen.findByTestId('workspace-ai-save'));
    expect(permissions.mock.calls).toEqual([['w-open']]);
    const wikis = await screen.findByTestId('ai-page-wiki');
    expect([...wikis.querySelectorAll('option')].map((one) => one.value)).toEqual(['w-open']);
    await fireEvent.click(screen.getByRole('button', { name: m.shared_cancel() }));

    await fireEvent.click(screen.getByTestId('ai-qa-jump-1'));
    expect(onJump).toHaveBeenCalledWith({ of: 'document', ...citation });
  });
});

const BLOCK = '0190a0a0-0000-7000-8000-000000000001';
const REFERENCE = { type: 'reference', attrs: { id: BLOCK } };

function answerOf(answerMarkdown: string, citekey = 'kim2026'): WorkspaceAiAskResult {
  const document = {
    blockId: BLOCK,
    containerId: 'c',
    containerKind: 'board' as const,
    containerTitle: '비공개 보드',
    title: '배포 일정',
    excerpt: '비밀 발췌',
  };
  const paper = { citekey, title: 'Attention', ownerId: 'o', libraryId: 'l', itemKey: 'k' };
  return {
    answerMarkdown,
    citations: [
      { index: 1, ...document },
      { index: 2, ...document, blockId: BLOCK.replace(/1$/, '2'), title: '안 쓴 문서' },
    ],
    papers: [{ index: 3, ...paper, excerpt: '논문 발췌' }],
    model: 'm',
    provider: 'p',
    truncated: false,
  };
}

describe('briefingBody', () => {
  it('cites as a body does, lists what is cited, and names no document', () => {
    const body = briefingBody(
      answerOf('## 요약\n\n**배포**는 14일 [1], 근거 [3] [9].'),
      '참고 문헌',
    );
    expect(validateDoc(body)).toEqual([]);
    const [, line, heading, list] = body.content ?? [];
    expect(line?.content).toEqual([
      { type: 'text', text: '배포', marks: [{ type: 'bold' }] },
      { type: 'text', text: '는 14일 ' },
      REFERENCE,
      { type: 'text', text: ', 근거 ' },
      { type: 'text', text: '[@kim2026]' },
      { type: 'text', text: ' [9].' },
    ]);
    expect(heading?.content).toEqual([{ type: 'text', text: '참고 문헌' }]);
    expect(list?.content?.map((item) => item.content?.[0]?.content?.[0])).toEqual([
      REFERENCE,
      { type: 'text', text: '[@kim2026]' },
    ]);
    const written = JSON.stringify(body);
    for (const secret of ['비공개 보드', '배포 일정', '비밀 발췌', '안 쓴 문서']) {
      expect(written).not.toContain(secret);
    }
  });

  it('leaves code as it is, no link that leads out, and no list where nothing is cited', () => {
    const answer = answerOf('`[1]` [밖](https://evil.example/?q=1) [안](/w/a)\n\n```\n[1]\n```');
    const body = briefingBody(answer, '참고 문헌');
    expect(validateDoc(body)).toEqual([]);
    expect(body.content?.map((node) => node.type)).toEqual(['paragraph', 'codeBlock']);
    const written = JSON.stringify(body);
    expect(written).not.toContain('evil.example');
    expect(written).toContain('"href":"/w/a"');
    expect(written).not.toContain('reference');
  });
});

describe('SaveBriefing', () => {
  it('makes one page, and writes into it again where the body failed the first time', async () => {
    const { workspace, backend, world } = setup();
    await workspace.load();
    const wiki = await backend.wiki.createWiki(world.workspace.id, {
      title: '운영 위키',
      visibility: 'open',
    });
    const onSaved = vi.fn();
    const answer = { ...answerOf('답은 이것입니다.'), citations: [] };
    render(SaveBriefing, {
      props: {
        workspace,
        answer,
        question: '배포  일정은?',
        wikis: [wiki],
        onCancel: vi.fn(),
        onSaved,
      },
    });
    expect(screen.getByTestId('ai-page-title')).toHaveValue('배포 일정은?');
    backend.wiki.failNext('patchPage', new BackendError(503, { detail: 'busy' }));
    await fireEvent.click(screen.getByTestId('ai-page-submit'));
    expect((await screen.findByTestId('ai-page-problem')).textContent).toContain(
      m.ai_page_body_missing(),
    );
    expect(onSaved).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId('ai-page-submit'));
    await waitFor(() => {
      expect(onSaved).toHaveBeenCalledTimes(1);
    });
    const pages = await backend.wiki.pages(wiki.id);
    expect(pages.map((page) => page.title)).toEqual(['배포 일정은?']);
    const page = await backend.wiki.page(wiki.id, pages[0]?.id ?? '');
    expect(JSON.stringify(page.body)).toContain('답은 이것입니다.');

    // A page with a body by now is opened as it is: nothing in it is written over.
    cleanup();
    const other = { ...answer, answerMarkdown: '다른 답' };
    const props = { workspace, answer: other, question: 'q', wikis: [wiki], onCancel: vi.fn() };
    render(SaveBriefing, { props: { ...props, onSaved, made: page } });
    await fireEvent.click(screen.getByTestId('ai-page-submit'));
    await waitFor(() => {
      expect(onSaved).toHaveBeenCalledTimes(2);
    });
    expect((await backend.wiki.page(wiki.id, page.id)).body).toEqual(page.body);
  });
});
