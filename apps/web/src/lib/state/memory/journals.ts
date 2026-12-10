/**
 * Lazy in-memory `Journals` backend (`Backend.journals`) for Vitest UI tests and offline demos.
 * Mirrors the server's keyset pagination (`(recordedAt DESC, id DESC)`), tag normalization
 * (lowercase, strip leading `#`, deduplicate, max 10 tags, max 40 chars), and trash/restore.
 */
import type { DocNode } from '../../editor/schema.ts';
import { createBoard, type Container } from '../../logic/wire.ts';
import {
  JOURNAL_MAX_TAGS,
  JOURNAL_PAGE_LIMIT,
  JOURNAL_TAG_MAX_CHARS,
  JOURNAL_TITLE_MAX_CHARS,
  type DeletedJournalEntry,
  type JournalDraft,
  type JournalEntriesPage,
  type JournalEntriesQuery,
  type JournalEntryDetail,
  type JournalEntryPatch,
  type JournalEntrySummary,
  type Journals,
  type JournalTagCount,
  type NewJournalEntryDraft,
} from '../journal-types.ts';
import type { Paging } from '../trash-reads.ts';

import { checkedBody } from './bodies.ts';
import { MemoryBodyVersions, writtenWhole } from './body-versions.ts';
import { fileAsNew } from './categories.ts';
import { memberRole, reads } from './container-access.ts';
import { pageOf } from './paging.ts';
import { fail } from './refuse.ts';
import { changeOf, copy, memberOf } from './shapes.ts';
import { checkWorkspace } from './spaces.ts';
import { deletion } from './trash.ts';
import { sealCountOf } from './wiki-revisions.ts';
import type { StoredBlock, StoredCard, World } from './world.ts';

const CONTROL_CHAR = /\p{Cc}/u;

export function normalizeJournalTags(raw: readonly string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const item of raw) {
    if (CONTROL_CHAR.test(item)) {
      fail(400, 'tag contains forbidden control characters', {
        field: 'tags',
        reason: 'invalid_characters',
      });
    }
    const clean = item
      .trim()
      .replace(/^#+/, '')
      .trim()
      .replace(/\s+/g, ' ')
      .normalize('NFC')
      .toLowerCase();
    if (!clean) continue;
    if (Array.from(clean).length > JOURNAL_TAG_MAX_CHARS) {
      fail(400, 'tag too long', { field: 'tags', reason: 'too_long' });
    }
    if (!seen.has(clean)) {
      seen.add(clean);
      out.push(clean);
      if (out.length > JOURNAL_MAX_TAGS) {
        fail(400, 'too many tags', { field: 'tags', reason: 'limit_reached' });
      }
    }
  }
  return out;
}

function previewAndTasks(body: DocNode | null): {
  previewText: string;
  hasBody: boolean;
  tasksDone: number;
  tasksTotal: number;
} {
  if (!body) return { previewText: '', hasBody: false, tasksDone: 0, tasksTotal: 0 };
  const words: string[] = [];
  let tasksDone = 0;
  let tasksTotal = 0;
  const walk = (node: DocNode): void => {
    if (node.type === 'taskItem') {
      tasksTotal += 1;
      if (node.attrs?.checked === true) tasksDone += 1;
    }
    if (typeof node.text === 'string' && node.text.trim()) words.push(node.text.trim());
    if (Array.isArray(node.content)) node.content.forEach(walk);
  };
  walk(body);
  const full = words.join(' ');
  return {
    previewText: full.length > 200 ? `${full.slice(0, 199)}…` : full,
    hasBody: full.length > 0 || (body.content?.length ?? 0) > 0,
    tasksDone,
    tasksTotal,
  };
}

function tagsOf(block: StoredBlock): string[] {
  const raw = block.fields.tags;
  return Array.isArray(raw) ? raw.filter((v): v is string => typeof v === 'string') : [];
}

function recordedAtOf(block: StoredBlock): number {
  return typeof block.fields.recordedAt === 'number' ? block.fields.recordedAt : block.createdAt;
}

function detailOf(block: StoredBlock): JournalEntryDetail {
  return {
    id: block.id,
    journalId: block.containerId,
    title: block.title,
    recordedAt: recordedAtOf(block),
    tags: tagsOf(block),
    body: copy(block.body ?? null),
    createdBy: block.createdBy,
    modifiedBy: block.modifiedBy,
    createdAt: block.createdAt,
    updatedAt: block.updatedAt,
  };
}

function summaryOf(block: StoredBlock, world: World): JournalEntrySummary {
  const stats = previewAndTasks(block.body ?? null);
  return {
    id: block.id,
    journalId: block.containerId,
    title: block.title,
    recordedAt: recordedAtOf(block),
    tags: tagsOf(block),
    ...stats,
    sealCount: sealCountOf(world, block.id),
    createdBy: block.createdBy,
    modifiedBy: block.modifiedBy,
    createdAt: block.createdAt,
    updatedAt: block.updatedAt,
  };
}

export class MemoryJournals implements Journals {
  readonly #world: World;
  readonly #userId: string;
  readonly #enter: () => Promise<void>;
  #bodyVersions: MemoryBodyVersions | undefined;

  constructor(world: World, userId: string, enter: () => Promise<void>) {
    this.#world = world;
    this.#userId = userId;
    this.#enter = enter;
  }

  get bodyVersions(): MemoryBodyVersions {
    this.#bodyVersions ??= new MemoryBodyVersions(
      this.#world,
      this.#userId,
      this.#enter,
      'journal_entry',
    );
    return this.#bodyVersions;
  }

  #journal(journalId: string): Container {
    const container = this.#world.containers.get(journalId);
    if (container?.kind !== 'journal' || !reads(this.#world, this.#userId, journalId)) {
      fail(404, 'journal not found');
    }
    return container;
  }

  #editableJournal(journalId: string): Container {
    const container = this.#journal(journalId);
    const role = memberRole(this.#world, this.#userId, journalId, 'journal');
    if (role !== 'admin' && role !== 'editor') fail(403, 'access denied');
    return container;
  }

  #entryBlock(journalId: string, entryId: string): StoredBlock {
    const block = this.#world.blocks.get(entryId);
    if (block?.containerId !== journalId || block.type !== 'journal_entry') {
      fail(404, 'journal entry not found');
    }
    return block;
  }

  async createJournal(workspaceId: string, draft: JournalDraft): Promise<Container> {
    await this.#enter();
    checkWorkspace(this.#world, this.#userId, workspaceId);
    const now = this.#world.now();
    const container: Container = {
      ...createBoard(),
      id: this.#world.newId(),
      workspaceId,
      kind: 'journal',
      title: draft.title?.trim() ?? '',
      description: draft.description ?? '',
      icon: draft.icon ?? '',
      visibility: draft.visibility ?? 'open',
      minimumRole: draft.minimumRole ?? 'editor',
      cardProperties: [],
      createdBy: this.#userId,
      modifiedBy: this.#userId,
      createdAt: now,
      updatedAt: now,
    };
    this.#world.containers.set(container.id, container);
    this.#world.members.set(container.id, [memberOf(container.id, this.#userId, 'admin')]);
    fileAsNew(this.#world, this.#userId, container);
    this.#world.tellUsers([this.#userId], { kind: 'container', container: copy(container) });
    return copy(container);
  }

  async listEntries(
    journalId: string,
    query: JournalEntriesQuery = {},
  ): Promise<JournalEntriesPage> {
    await this.#enter();
    this.#journal(journalId);
    const limit = Math.max(1, Math.min(query.limit ?? JOURNAL_PAGE_LIMIT, 100));
    const normalizedTag = query.tag ? normalizeJournalTags([query.tag])[0] : undefined;
    const rows = this.#world
      .blocksOf(journalId)
      .filter((b) => b.type === 'journal_entry')
      .filter((b) => {
        const ts = recordedAtOf(b);
        if (query.from !== undefined && ts < query.from) return false;
        if (query.to !== undefined && ts > query.to) return false;
        if (normalizedTag && !tagsOf(b).includes(normalizedTag)) return false;
        if (query.beforeRecordedAt !== undefined && query.beforeId !== undefined) {
          if (ts > query.beforeRecordedAt) return false;
          if (ts === query.beforeRecordedAt && b.id >= query.beforeId) return false;
        }
        return true;
      })
      .sort((a, b) => {
        const diff = recordedAtOf(b) - recordedAtOf(a);
        return diff !== 0 ? diff : b.id.localeCompare(a.id);
      });
    const hasMore = rows.length > limit;
    const slice = rows.slice(0, limit).map((row) => summaryOf(row, this.#world));
    const last = slice.at(-1);
    return {
      entries: slice,
      hasMore,
      ...(hasMore && last ? { nextBeforeRecordedAt: last.recordedAt, nextBeforeId: last.id } : {}),
    };
  }

  async listTags(journalId: string): Promise<JournalTagCount[]> {
    await this.#enter();
    this.#journal(journalId);
    const counts = new Map<string, number>();
    for (const block of this.#world.blocksOf(journalId)) {
      if (block.type !== 'journal_entry') continue;
      for (const tag of tagsOf(block)) counts.set(tag, (counts.get(tag) ?? 0) + 1);
    }
    return [...counts.entries()]
      .map(([tag, count]) => ({ tag, count }))
      .sort((a, b) => b.count - a.count || a.tag.localeCompare(b.tag));
  }

  async getEntry(journalId: string, entryId: string): Promise<JournalEntryDetail> {
    await this.#enter();
    this.#journal(journalId);
    return detailOf(this.#entryBlock(journalId, entryId));
  }

  async createEntry(journalId: string, draft: NewJournalEntryDraft): Promise<JournalEntryDetail> {
    await this.#enter();
    this.#editableJournal(journalId);
    const title = draft.title?.trim() ?? '';
    if (Array.from(title).length > JOURNAL_TITLE_MAX_CHARS) {
      fail(400, 'title too long', { field: 'title', reason: 'too_long' });
    }
    const tags = normalizeJournalTags(draft.tags ?? []);
    const now = this.#world.now();
    const recordedAt = draft.recordedAt ?? now;
    const body = draft.body !== undefined ? checkedBody(this.#world, journalId, draft.body) : null;
    const block: StoredBlock = {
      id: this.#world.newId(),
      containerId: journalId,
      parentId: '',
      type: 'journal_entry',
      title,
      fields: { recordedAt, tags, bodyUpdatedAt: now },
      body: null,
      createdBy: this.#userId,
      modifiedBy: this.#userId,
      createdAt: now,
      updatedAt: now,
    };
    this.#world.blocks.set(block.id, block);
    if (body) {
      writtenWhole(this.#world, block as StoredCard, body, this.#userId, () => {
        block.body = body;
      });
    }
    this.#world.tellContainer(journalId, changeOf(journalId, block));
    return detailOf(block);
  }

  async patchEntry(
    journalId: string,
    entryId: string,
    patch: JournalEntryPatch,
  ): Promise<JournalEntryDetail> {
    await this.#enter();
    this.#editableJournal(journalId);
    const block = this.#entryBlock(journalId, entryId);
    const now = this.#world.now();
    const nextFields = { ...block.fields };
    let nextTitle = block.title;
    let nextBody = block.body ?? null;
    if (patch.title !== undefined) {
      const trimmed = patch.title.trim();
      if (Array.from(trimmed).length > JOURNAL_TITLE_MAX_CHARS) {
        fail(400, 'title too long', { field: 'title', reason: 'too_long' });
      }
      nextTitle = trimmed;
    }
    if (patch.recordedAt !== undefined) nextFields.recordedAt = patch.recordedAt;
    if (patch.tags !== undefined) nextFields.tags = normalizeJournalTags(patch.tags);
    if (patch.body !== undefined) {
      nextBody = checkedBody(this.#world, journalId, patch.body);
      nextFields.bodyUpdatedAt = now;
    }
    const write = (): void => {
      block.title = nextTitle;
      block.fields = nextFields;
      block.body = nextBody;
      block.modifiedBy = this.#userId;
      block.updatedAt = now;
    };
    if (patch.body !== undefined) {
      writtenWhole(this.#world, block as StoredCard, nextBody, this.#userId, write);
      this.#world.bodyWritten?.(block.id);
    } else {
      write();
    }
    this.#world.tellContainer(journalId, changeOf(journalId, block));
    return detailOf(block);
  }

  async deleteEntry(journalId: string, entryId: string): Promise<void> {
    await this.#enter();
    this.#editableJournal(journalId);
    const block = this.#entryBlock(journalId, entryId);
    this.#world.bodyFlushed?.(entryId);
    this.#world.deletedBlocks.set(entryId, {
      containerId: journalId,
      blocks: [block],
      ...deletion({ world: this.#world, userId: this.#userId }),
    });
    this.#world.blocks.delete(entryId);
    this.#world.tellContainer(journalId, {
      kind: 'blocksDeleted',
      containerId: journalId,
      blockIds: [entryId],
    });
  }

  async deletedEntries(journalId: string, paging?: Paging): Promise<DeletedJournalEntry[]> {
    await this.#enter();
    this.#editableJournal(journalId);
    const list: DeletedJournalEntry[] = [];
    for (const deleted of this.#world.deletedBlocks.values()) {
      const [block] = deleted.blocks;
      if (deleted.containerId !== journalId || block?.type !== 'journal_entry') continue;
      list.push({
        id: block.id,
        title: block.title,
        recordedAt: recordedAtOf(block),
        tags: tagsOf(block),
        deletedAt: deleted.deletedAt,
        deletedBy: deleted.deletedBy,
      });
    }
    list.sort((a, b) => b.deletedAt - a.deletedAt);
    return pageOf(list, paging);
  }

  async restoreEntry(journalId: string, entryId: string): Promise<JournalEntryDetail> {
    await this.#enter();
    this.#editableJournal(journalId);
    const trashed = this.#world.deletedBlocks.get(entryId);
    const [block] = trashed?.blocks ?? [];
    if (trashed?.containerId !== journalId || block?.type !== 'journal_entry') {
      fail(404, 'deleted entry not found');
    }
    this.#world.deletedBlocks.delete(entryId);
    const now = this.#world.now();
    const restored: StoredBlock = {
      ...block,
      modifiedBy: this.#userId,
      updatedAt: now,
    };
    this.#world.blocks.set(restored.id, restored);
    this.#world.tellContainer(journalId, changeOf(journalId, restored));
    return detailOf(restored);
  }
}
