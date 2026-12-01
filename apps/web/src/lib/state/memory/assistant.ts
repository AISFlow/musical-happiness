/**
 * Deterministic local AI assistant for the in-memory backend, enabled only when
 * `World.aiEnabled` is turned on (e.g. `?ai=1` in preview/E2E). Mirrors the
 * server's `InShared` wall and `BlockType` guard: never offered in a personal
 * space and never answers for diaries or chapters.
 */
import type { AiAsk, AiAvailability, AiSuggestion, Assistant } from '../assistant.ts';

import { reads } from './container-access.ts';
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
  }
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
    if (
      !this.#world.aiEnabled ||
      workspaceId !== this.#world.workspace.id ||
      this.#world.workspace.kind === 'personal'
    ) {
      fail(403, 'ai_disabled', { reason: 'ai_disabled' });
    }
    const [containerId, blockId, expectedType] = targetIds(ask);
    const container = this.#world.containers.get(containerId);
    if (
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
    if (signal?.aborted) throw new DOMException('Aborted', 'AbortError');
    const title = block.title || expectedType;
    const pieces =
      ask.action === 'checklist'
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
}
