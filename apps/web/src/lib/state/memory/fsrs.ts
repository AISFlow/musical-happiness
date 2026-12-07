/**
 * In-memory FSRS flashcards backend for unit tests, Storybook, and standalone
 * mode. Enforces personal user isolation, live container read-permission checks
 * on source jump, deterministic interval previews, and bounded Anki `.tsv` I/O.
 */
import { hasClozeSyntax } from '../../logic/fsrs-cloze.ts';
import type { DownloadedFile } from '../backend-model.ts';
import type {
  AnkiImportResult,
  CreateFsrsCardRequest,
  ExportAnkiTsvOptions,
  FsrsApi,
  FsrsCardList,
  FsrsCardView,
  FsrsIntervalPreviews,
  FsrsRating,
  FsrsReviewLog,
  FsrsSourceAnchor,
  FsrsSourceJump,
  FsrsState,
  ImportAnkiTsvRequest,
  ListFsrsCardsQuery,
  PatchFsrsCardRequest,
  ReviewedFsrsCard,
} from '../fsrs-types.ts';

import { reads } from './container-access.ts';
import { fail } from './refuse.ts';
import { copy } from './shapes.ts';
import { checkWorkspace } from './spaces.ts';
import type { World } from './world.ts';

interface StoredFsrsCard {
  userId: string;
  card: Omit<FsrsCardView, 'nextIntervals'>;
}

const MINUTE_SECONDS = 60;
const DAY_SECONDS = 86_400;
const MAX_IMPORT_BYTES = 2 * 1024 * 1024;
const MAX_IMPORT_ROWS = 2000;

const decks = new WeakMap<World, StoredFsrsCard[]>();

function storeOf(world: World): StoredFsrsCard[] {
  let list = decks.get(world);
  if (!list) {
    list = [];
    decks.set(world, list);
  }
  return list;
}

function previewIntervals(
  card: Omit<FsrsCardView, 'nextIntervals'>,
  now: number,
): FsrsIntervalPreviews {
  const baseDays = Math.max(1, Math.round(card.stability || 1));
  const againSec = 10 * MINUTE_SECONDS;
  const hardSec =
    card.reps === 0 ? 12 * 3600 : Math.max(1, Math.round(baseDays * 1.2)) * DAY_SECONDS;
  const goodSec =
    card.reps === 0 ? 2 * DAY_SECONDS : Math.max(2, Math.round(baseDays * 2.2)) * DAY_SECONDS;
  const easySec =
    card.reps === 0 ? 6 * DAY_SECONDS : Math.max(4, Math.round(baseDays * 3.5)) * DAY_SECONDS;
  return {
    again: { intervalSeconds: againSec, dueAt: now + againSec * 1000 },
    hard: { intervalSeconds: hardSec, dueAt: now + hardSec * 1000 },
    good: { intervalSeconds: goodSec, dueAt: now + goodSec * 1000 },
    easy: { intervalSeconds: easySec, dueAt: now + easySec * 1000 },
  };
}

function toView(card: Omit<FsrsCardView, 'nextIntervals'>, now: number): FsrsCardView {
  return { ...copy(card), nextIntervals: previewIntervals(card, now) };
}

function sanitizeCell(raw: string): string {
  const trimmed = raw.replace(/\r/g, '').trim();
  return /^[=+\-@\t]/.test(trimmed) ? `'${trimmed}` : trimmed;
}

function unavailableJump(reason: 'no_source' | 'unavailable'): FsrsSourceJump {
  return {
    available: false,
    reason,
    sourceKind: null,
    containerId: null,
    targetId: null,
    containerTitle: null,
    targetTitle: null,
    fileSize: null,
    pageNumber: null,
    sectionAnchor: null,
    quote: null,
  };
}

function resolveAnchor(world: World, userId: string, source: FsrsSourceAnchor): FsrsSourceJump {
  if (source.kind === 'paper') {
    if (source.containerId && !reads(world, userId, source.containerId)) {
      return unavailableJump('unavailable');
    }
    const container = source.containerId ? world.containers.get(source.containerId) : undefined;
    return {
      available: true,
      reason: null,
      sourceKind: 'paper',
      containerId: source.containerId ?? null,
      targetId: source.targetId,
      containerTitle: container?.title ?? null,
      targetTitle: null,
      fileSize: null,
      pageNumber: source.pageNumber ?? null,
      sectionAnchor: source.sectionAnchor ?? null,
      quote: source.quote ?? null,
    };
  }

  const containerId = source.containerId ?? '';
  const container = world.containers.get(containerId);
  if (!container || container.kind === 'diary' || !reads(world, userId, containerId)) {
    return unavailableJump('unavailable');
  }

  if (source.kind === 'file') {
    const file = world.files.get(source.targetId);
    if (file?.containerId !== containerId) return unavailableJump('unavailable');
    return {
      available: true,
      reason: null,
      sourceKind: 'file',
      containerId,
      targetId: file.fileId,
      containerTitle: container.title,
      targetTitle: file.name,
      fileSize: file.size,
      pageNumber: source.pageNumber ?? null,
      sectionAnchor: source.sectionAnchor ?? null,
      quote: source.quote ?? null,
    };
  }

  const block = world.blocks.get(source.targetId);
  if (block?.containerId !== containerId) return unavailableJump('unavailable');
  return {
    available: true,
    reason: null,
    sourceKind: source.kind,
    containerId,
    targetId: block.id,
    containerTitle: container.title,
    targetTitle: block.title,
    fileSize: null,
    pageNumber: source.pageNumber ?? null,
    sectionAnchor: source.sectionAnchor ?? null,
    quote: source.quote ?? null,
  };
}

export class MemoryFsrs implements FsrsApi {
  readonly #world: World;
  readonly #userId: string;
  readonly #gate: () => Promise<void>;

  constructor(world: World, userId: string, gate: () => Promise<void>) {
    this.#world = world;
    this.#userId = userId;
    this.#gate = gate;
  }

  #owned(workspaceId: string): StoredFsrsCard[] {
    return storeOf(this.#world).filter(
      (entry) => entry.userId === this.#userId && entry.card.workspaceId === workspaceId,
    );
  }

  async listCards(workspaceId: string, query: ListFsrsCardsQuery = {}): Promise<FsrsCardList> {
    await this.#gate();
    checkWorkspace(this.#world, this.#userId, workspaceId);
    const now = this.#world.now();
    const all = this.#owned(workspaceId);
    const dueCount = all.filter((entry) => entry.card.dueAt <= now).length;
    const limit = Math.min(Math.max(1, query.limit ?? 200), 500);
    const filtered = all
      .filter((entry) => {
        if (query.dueOnly && entry.card.dueAt > now) return false;
        if (query.deckContainerId && entry.card.deckContainerId !== query.deckContainerId) {
          return false;
        }
        if (query.sourceKind && entry.card.source?.kind !== query.sourceKind) return false;
        if (query.sourceTargetId && entry.card.source?.targetId !== query.sourceTargetId) {
          return false;
        }
        if (query.tag && !entry.card.tags.includes(query.tag)) return false;
        return true;
      })
      .sort((a, b) => a.card.dueAt - b.card.dueAt)
      .slice(0, limit)
      .map((entry) => toView(entry.card, now));
    return { cards: filtered, dueCount, totalCount: all.length, canUseFsrs: true };
  }

  async createCard(workspaceId: string, request: CreateFsrsCardRequest): Promise<FsrsCardView> {
    await this.#gate();
    checkWorkspace(this.#world, this.#userId, workspaceId);
    const front = request.front.trim();
    const back = (request.back ?? '').trim();
    if (front === '') fail(400, 'front cannot be empty', { field: 'front' });
    if (request.cardKind === 'qa' && back === '') {
      fail(400, 'back is required for Q/A cards', { field: 'back' });
    }
    if (request.cardKind === 'cloze' && !hasClozeSyntax(front)) {
      fail(400, 'cloze card requires {{c1::...}} syntax', { field: 'front' });
    }
    if (request.source && !resolveAnchor(this.#world, this.#userId, request.source).available) {
      fail(404, 'source target not found', { field: 'source' });
    }
    const now = this.#world.now();
    const card: Omit<FsrsCardView, 'nextIntervals'> = {
      id: this.#world.newId(),
      workspaceId,
      deckContainerId: request.deckContainerId ?? null,
      cardKind: request.cardKind,
      front,
      back,
      clozeIndex: request.clozeIndex ?? 1,
      tags: [...new Set((request.tags ?? []).map((t) => t.trim()).filter(Boolean))].slice(0, 20),
      source: request.source ? copy(request.source) : null,
      state: 'new',
      stability: 0,
      difficulty: 0,
      elapsedDays: 0,
      scheduledDays: 0,
      reps: 0,
      lapses: 0,
      dueAt: now,
      lastReviewAt: null,
      createdAt: now,
      updatedAt: now,
    };
    storeOf(this.#world).push({ userId: this.#userId, card });
    return toView(card, now);
  }

  async patchCard(
    workspaceId: string,
    cardId: string,
    request: PatchFsrsCardRequest,
  ): Promise<FsrsCardView> {
    await this.#gate();
    checkWorkspace(this.#world, this.#userId, workspaceId);
    const entry = this.#owned(workspaceId).find((item) => item.card.id === cardId);
    if (!entry) fail(404, 'flashcard not found');
    const now = this.#world.now();
    if (request.front !== undefined && request.front !== null) {
      const next = request.front.trim();
      if (next === '') fail(400, 'front cannot be empty', { field: 'front' });
      entry.card.front = next;
    }
    if (request.back !== undefined && request.back !== null) {
      entry.card.back = request.back.trim();
    }
    if (request.clozeIndex !== undefined && request.clozeIndex !== null) {
      entry.card.clozeIndex = request.clozeIndex;
    }
    if (request.tags !== undefined && request.tags !== null) {
      entry.card.tags = [...new Set(request.tags.map((t) => t.trim()).filter(Boolean))].slice(
        0,
        20,
      );
    }
    entry.card.updatedAt = now;
    return toView(entry.card, now);
  }

  async deleteCard(workspaceId: string, cardId: string): Promise<void> {
    await this.#gate();
    checkWorkspace(this.#world, this.#userId, workspaceId);
    const list = storeOf(this.#world);
    const index = list.findIndex(
      (item) =>
        item.userId === this.#userId &&
        item.card.workspaceId === workspaceId &&
        item.card.id === cardId,
    );
    if (index < 0) fail(404, 'flashcard not found');
    list.splice(index, 1);
  }

  async reviewCard(
    workspaceId: string,
    cardId: string,
    rating: FsrsRating,
  ): Promise<ReviewedFsrsCard> {
    await this.#gate();
    checkWorkspace(this.#world, this.#userId, workspaceId);
    const entry = this.#owned(workspaceId).find((item) => item.card.id === cardId);
    if (!entry) fail(404, 'flashcard not found');
    const now = this.#world.now();
    const prev = copy(entry.card);
    const chosen = previewIntervals(entry.card, now)[rating];
    const nextState: FsrsState =
      rating === 'again' ? (prev.state === 'review' ? 'relearning' : 'learning') : 'review';
    const scheduledDays = chosen.intervalSeconds / DAY_SECONDS;
    entry.card.state = nextState;
    entry.card.stability = Math.max(0.5, scheduledDays);
    entry.card.difficulty = Math.min(
      10,
      Math.max(1, (prev.difficulty || 5) + (rating === 'again' ? 1 : rating === 'easy' ? -0.5 : 0)),
    );
    entry.card.elapsedDays = prev.lastReviewAt
      ? Math.max(0, (now - prev.lastReviewAt) / (DAY_SECONDS * 1000))
      : 0;
    entry.card.scheduledDays = scheduledDays;
    entry.card.reps += 1;
    if (rating === 'again' && prev.state === 'review') entry.card.lapses += 1;
    entry.card.dueAt = chosen.dueAt;
    entry.card.lastReviewAt = now;
    entry.card.updatedAt = now;

    const log: FsrsReviewLog = {
      id: this.#world.newId(),
      cardId,
      rating,
      stateBefore: prev.state,
      stateAfter: nextState,
      stabilityBefore: prev.stability,
      stabilityAfter: entry.card.stability,
      difficultyBefore: prev.difficulty,
      difficultyAfter: entry.card.difficulty,
      elapsedDays: entry.card.elapsedDays,
      scheduledDays,
      reviewedAt: now,
    };
    return { card: toView(entry.card, now), log };
  }

  async resolveSource(workspaceId: string, cardId: string): Promise<FsrsSourceJump> {
    await this.#gate();
    checkWorkspace(this.#world, this.#userId, workspaceId);
    const entry = this.#owned(workspaceId).find((item) => item.card.id === cardId);
    if (!entry) fail(404, 'flashcard not found');
    if (!entry.card.source) return unavailableJump('no_source');
    return resolveAnchor(this.#world, this.#userId, entry.card.source);
  }

  async importTsv(workspaceId: string, request: ImportAnkiTsvRequest): Promise<AnkiImportResult> {
    await this.#gate();
    checkWorkspace(this.#world, this.#userId, workspaceId);
    if (new TextEncoder().encode(request.content).length > MAX_IMPORT_BYTES) {
      fail(413, 'TSV payload exceeds 2 MiB limit');
    }
    const text = request.content.replace(/^\uFEFF/, '');
    const lines = text.split(/\r?\n/);
    if (lines.length > MAX_IMPORT_ROWS) fail(400, 'too many rows in TSV');
    const cards: FsrsCardView[] = [];
    const warnings: string[] = [];
    let skippedCount = 0;

    for (const [idx, raw] of lines.entries()) {
      const trimmed = raw.trim();
      if (trimmed === '' || trimmed.startsWith('#')) continue;
      const cols = raw.split('\t');
      const front = (cols[0] ?? '').trim();
      const back = (cols[1] ?? '').trim();
      const tags = (cols[2] ?? '').split(/\s+/).filter(Boolean);
      const isCloze = hasClozeSyntax(front);
      if (front === '' || (!isCloze && back === '')) {
        skippedCount += 1;
        if (warnings.length < 50) warnings.push(`Line ${idx + 1}: missing required column`);
        continue;
      }
      const created = await this.createCard(workspaceId, {
        cardKind: isCloze ? 'cloze' : 'qa',
        front,
        back,
        tags,
        deckContainerId: request.deckContainerId ?? null,
      });
      cards.push(created);
    }
    return { importedCount: cards.length, skippedCount, warnings, cards };
  }

  async exportTsv(
    workspaceId: string,
    options: ExportAnkiTsvOptions = {},
  ): Promise<DownloadedFile> {
    await this.#gate();
    checkWorkspace(this.#world, this.#userId, workspaceId);
    const rows = this.#owned(workspaceId)
      .filter(
        (entry) =>
          !options.deckContainerId || entry.card.deckContainerId === options.deckContainerId,
      )
      .map((entry) => {
        const front = sanitizeCell(entry.card.front.replace(/\t/g, ' ').replace(/\n/g, '<br>'));
        const back = sanitizeCell(entry.card.back.replace(/\t/g, ' ').replace(/\n/g, '<br>'));
        const tags = sanitizeCell(entry.card.tags.join(' '));
        return `${front}\t${back}\t${tags}\t${entry.card.cardKind}`;
      });
    const header = '#separator:tab\n#html:false\n#columns:Front\tBack\tTags\tKind\n';
    const body = `${options.bom ? '\uFEFF' : ''}${header}${rows.join('\n')}${rows.length > 0 ? '\n' : ''}`;
    return {
      bytes: new Blob([body], { type: 'text/tab-separated-values;charset=utf-8' }),
      name: 'fvoci-flashcards.tsv',
    };
  }
}
