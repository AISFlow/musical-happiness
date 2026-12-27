/**
 * Deterministic local AI assistant for the in-memory backend, enabled only when
 * `World.aiEnabled` is turned on (e.g. `?ai=1` in preview/E2E). Mirrors the
 * server's `InShared` wall and `BlockType` guard: never offered in a personal
 * space and never answers for diaries or chapters.
 */
import type {
  AiAsk,
  AiAvailability,
  AiDrafts,
  AiSuggestion,
  Assistant,
  BoardAiAutofillInput,
  BoardAiAutofillItem,
  BoardAiAutofillResult,
  WorkspaceAiAskInput,
  WorkspaceAiAskResult,
  WorkspaceAiCitation,
  WorkspaceAiKind,
} from '../assistant.ts';
import { AI_AUTOFILL_MAX_CARDS } from '../assistant.ts';

import { memoryPermissionsOf, reads } from './container-access.ts';
import { fail } from './refuse.ts';
import type { World } from './world.ts';

function targetIds(ask: AiAsk): [containerId: string, blockId: string, blockType: string] {
  switch (ask.target.kind) {
    case 'card':
      return [ask.target.boardId, ask.target.cardId, 'card'];
    case 'page':
      return [ask.target.wikiId, ask.target.pageId, 'page'];
    case 'unit':
      return [ask.target.courseId, ask.target.unitId, 'unit'];
    case 'journal_entry':
      return [ask.target.journalId, ask.target.entryId, 'journal_entry'];
  }
}

/** The drafts of a document called `title`; `undefined` for an action that writes a text. */
function draftsFor(action: AiAsk['action'], title: string): AiDrafts | undefined {
  if (action === 'extract_actions') {
    return {
      kind: 'action_items',
      items: [
        { title: `${title} 검토`, notes: '다음 회의 전까지', dueDate: '2026-12-31' },
        { title: `${title} 공유`, notes: null, dueDate: null },
      ],
    };
  }
  if (action !== 'draft_flashcards') return undefined;
  return {
    kind: 'flashcards',
    items: [
      { kind: 'qa', front: `${title}의 핵심은 무엇인가요?`, back: '스스로 설명할 수 있는 한 문장' },
      { kind: 'cloze', front: `{{c1::${title}}}에서 배운 내용을 복습합니다.`, back: '' },
    ],
  };
}

export class MemoryAssistant implements Assistant {
  readonly #world: World;
  readonly #userId: string;

  constructor(world: World, userId: string) {
    this.#world = world;
    this.#userId = userId;
  }

  availability(workspaceId: string): Promise<AiAvailability> {
    if (!this.#world.aiEnabled) return Promise.resolve('unavailable');
    const shared =
      workspaceId === this.#world.workspace.id && this.#world.workspace.kind !== 'personal';
    return Promise.resolve(shared ? 'available' : 'unavailable');
  }

  available(workspaceId: string): Promise<boolean> {
    return this.availability(workspaceId).then((state) => state === 'available');
  }

  async suggest(
    workspaceId: string,
    ask: AiAsk,
    onText: (text: string) => void,
    signal?: AbortSignal,
  ): Promise<AiSuggestion> {
    const [containerId, blockId, expectedType] = targetIds(ask);
    const container = this.#world.containers.get(containerId);
    if (
      workspaceId !== this.#world.workspace.id ||
      container?.workspaceId !== workspaceId ||
      container.kind === 'diary' ||
      !reads(this.#world, this.#userId, containerId)
    ) {
      fail(404, 'not found');
    }
    const block = this.#world.blocks.get(blockId);
    if (block?.containerId !== containerId || block.type !== expectedType) {
      fail(404, 'not found');
    }
    if (ask.action === 'quiz' && block.type !== 'unit') {
      fail(400, 'quiz is only available for course units', { field: 'action', reason: 'invalid' });
    }
    if (!this.#world.aiEnabled || this.#world.workspace.kind === 'personal') {
      fail(403, 'ai_disabled', { reason: 'ai_disabled' });
    }
    if (signal?.aborted) throw new DOMException('Aborted', 'AbortError');
    const title = block.title || expectedType;
    const drafts = draftsFor(ask.action, title);
    if (drafts) return { result: '', drafts, model: 'memory-assistant', truncated: false };
    const pieces =
      ask.action === 'quiz'
        ? [
            `<details>\n<summary>Q1. ${title}의 핵심 개념은 무엇인가요?</summary>\n\n`,
            `${title}에서 다루는 핵심 규칙을 스스로 설명할 수 있어야 합니다.\n\n</details>\n\n` +
              `<details>\n<summary>Q2. ${title} 적용 시 주의할 점은 무엇인가요?</summary>\n\n` +
              `예외 상황과 경계 조건을 함께 확인해야 합니다.\n\n</details>\n\n` +
              `<details>\n<summary>Q3. ${title} 내용을 실전에 어떻게 활용하나요?</summary>\n\n` +
              `작은 예제에 직접 적용하며 동작을 검증합니다.\n\n</details>`,
          ]
        : ask.action === 'checklist'
          ? [`- [ ] ${title} `, '핵심 정리']
          : ask.action === 'improve'
            ? [`${title} — `, '다듬은 초안']
            : [`${title} `, '요약'];
    for (const piece of pieces) {
      await Promise.resolve();
      if (signal?.aborted) throw new DOMException('Aborted', 'AbortError');
      onText(piece);
    }
    return { result: pieces.join(''), model: 'memory-assistant', truncated: false };
  }

  async askWorkspace(
    workspaceId: string,
    input: WorkspaceAiAskInput,
    signal?: AbortSignal,
  ): Promise<WorkspaceAiAskResult> {
    if (workspaceId !== this.#world.workspace.id) fail(404, 'workspace not found');
    if (!this.#world.aiEnabled || this.#world.workspace.kind === 'personal') {
      fail(403, 'ai_disabled', { reason: 'ai_disabled' });
    }
    const allowedKinds = new Set<WorkspaceAiKind>(
      input.includeKinds && input.includeKinds.length > 0
        ? input.includeKinds
        : ['board', 'wiki', 'course'],
    );
    const scopeIds = new Set(input.scopeContainerIds ?? []);
    for (const id of scopeIds) {
      const container = this.#world.containers.get(id);
      if (
        container?.workspaceId !== workspaceId ||
        container.isTemplate ||
        (container.kind !== 'board' && container.kind !== 'wiki' && container.kind !== 'course') ||
        !reads(this.#world, this.#userId, id)
      ) {
        fail(404, 'container not found');
      }
    }
    if (signal?.aborted) throw new DOMException('Aborted', 'AbortError');
    await Promise.resolve();
    const needles = input.question
      .toLowerCase()
      .split(/[^\p{L}\p{N}]+/u)
      .filter((word) => word.length >= 2);
    const citations: WorkspaceAiCitation[] = [];
    for (const block of this.#world.blocks.values()) {
      if (block.type !== 'card' && block.type !== 'page' && block.type !== 'unit') continue;
      if (block.fields.isTemplate === true) continue;
      const container = this.#world.containers.get(block.containerId);
      if (container?.workspaceId !== workspaceId || container.isTemplate) continue;
      if (container.kind !== 'board' && container.kind !== 'wiki' && container.kind !== 'course') {
        continue;
      }
      if (!allowedKinds.has(container.kind)) continue;
      if (scopeIds.size > 0 && !scopeIds.has(container.id)) continue;
      if (!reads(this.#world, this.#userId, container.id)) continue;
      const haystack = `${container.title} ${block.title}`.toLowerCase();
      if (needles.length > 0 && !needles.some((needle) => haystack.includes(needle))) continue;
      citations.push({
        index: citations.length + 1,
        blockId: block.id,
        containerId: container.id,
        containerKind: container.kind,
        containerTitle: container.title,
        title: block.title || block.type,
        excerpt: block.title || container.title,
      });
      if (citations.length >= 8) break;
    }
    if (citations.length === 0) {
      return {
        answerMarkdown: '',
        citations: [],
        papers: [],
        model: 'memory-assistant',
        provider: 'anthropic',
        truncated: false,
      };
    }
    const lines = citations.map((item) => `- **${item.title}** [${item.index}]`);
    return {
      answerMarkdown: lines.join('\n'),
      citations,
      papers: [],
      model: 'memory-assistant',
      provider: 'anthropic',
      truncated: false,
    };
  }

  async autofillBoard(
    workspaceId: string,
    boardId: string,
    input: BoardAiAutofillInput,
    signal?: AbortSignal,
  ): Promise<BoardAiAutofillResult> {
    if (workspaceId !== this.#world.workspace.id) fail(404, 'workspace not found');
    const board = this.#world.containers.get(boardId);
    if (board?.workspaceId !== workspaceId || board.kind !== 'board' || board.isTemplate) {
      fail(404, 'board not found');
    }
    if (!memoryPermissionsOf(this.#world, this.#userId, boardId).canEdit) fail(403, 'forbidden');
    if (
      input.cardIds.length === 0 ||
      input.cardIds.length > AI_AUTOFILL_MAX_CARDS ||
      new Set(input.cardIds).size !== input.cardIds.length
    ) {
      fail(400, 'invalid cardIds');
    }
    if (input.preset === 'custom' && !input.customInstruction?.trim()) {
      fail(400, 'customInstruction is required');
    }
    const prop = board.cardProperties.find((item) => item.id === input.propertyId);
    if (!prop || (prop.type !== 'text' && prop.type !== 'multiSelect')) {
      fail(400, 'unsupported propertyId');
    }
    if (!this.#world.aiEnabled || this.#world.workspace.kind === 'personal') {
      fail(403, 'ai_disabled', { reason: 'ai_disabled' });
    }
    if (signal?.aborted) throw new DOMException('Aborted', 'AbortError');
    await Promise.resolve();
    // A request given up while it runs writes nothing, as on the server.
    if (signal?.aborted) throw new DOMException('Aborted', 'AbortError');
    // Every card is found before any is written, as the server reads them all first.
    const cards = input.cardIds.map((cardId) => {
      const card = this.#world.blocks.get(cardId);
      if (card?.containerId !== boardId || card.type !== 'card') fail(404, 'card not found');
      return card;
    });
    const items: BoardAiAutofillItem[] = [];
    for (const card of cards) {
      const cardId = card.id;
      const title = card.title.trim();
      if (!title) {
        items.push({ cardId, status: 'skipped', value: null, reason: 'empty_card' });
        continue;
      }
      const value: string | string[] =
        prop.type === 'multiSelect'
          ? prop.options.slice(0, 2).map((opt) => opt.id)
          : `${title} (${input.preset})`;
      if (Array.isArray(value) && value.length === 0) {
        items.push({ cardId, status: 'skipped', value: null, reason: 'no_matching_options' });
        continue;
      }
      const nextProps = { ...(card.fields.properties ?? {}), [prop.id]: value };
      card.fields = { ...card.fields, properties: nextProps };
      items.push({ cardId, status: 'updated', value });
    }
    return {
      propertyId: prop.id,
      model: 'memory-assistant',
      provider: 'anthropic',
      items,
    };
  }
}
