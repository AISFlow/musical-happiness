/**
 * UI tests for `WorkspaceAiDialog.svelte`: unconfigured calm empty state,
 * non-diary scope chips, grounded Markdown answer with clickable `[1]` citation
 * chips, expandable `<ol>` source cards, and 1-click navigation.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import WorkspaceAiDialog from '$lib/features/ai/WorkspaceAiDialog.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import type {
  Assistant,
  WorkspaceAiAskInput,
  WorkspaceAiAskResult,
  WorkspaceAiCitation,
} from '$lib/state/assistant.ts';
import { BackendError } from '$lib/state/backend.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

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
    props: { open: true, workspace, hrefOf: () => '#', onJump: vi.fn(), returnTo: () => undefined },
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
    const askSpy = vi.fn((_wsId: string, _input: WorkspaceAiAskInput) =>
      Promise.resolve({
        answerMarkdown: '스테이징 배포는 **5월 14일**입니다 [1].',
        citations: [citation],
        model: 'claude-opus-5-5',
        provider: 'anthropic',
        truncated: false,
      }),
    );
    const onJump = vi.fn();
    const { workspace } = makeWorkspace(true, askSpy);

    render(WorkspaceAiDialog, {
      props: {
        open: true,
        workspace,
        hrefOf: (c: WorkspaceAiCitation) => `/w/acme/b/${c.containerId}/c/${c.blockId}`,
        onJump,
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
    expect(screen.queryByTestId('ai-qa-excerpt-1')).toBeNull();
    await fireEvent.click(citeButton);
    expect((await screen.findByTestId('ai-qa-excerpt-1')).textContent).toContain('5월 14일');

    await fireEvent.click(screen.getByTestId('ai-qa-jump-1'));
    expect(onJump).toHaveBeenCalledWith(citation);
  });
});
