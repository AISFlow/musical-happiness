/**
 * Lazy in-memory implementation of `MigrationHubApi` for Vitest unit tests and
 * non-live Playwright runs (`+0 B` in pre-auth/shell/board/wiki chunks).
 */
import { createBoardView, createId } from '../../logic/wire.ts';
import { BackendError, type UploadOptions, type User } from '../backend.ts';
import type {
  CommitMigrationInput,
  CommitMigrationResponse,
  ConceptBridgeKey,
  ExportFormat,
  CreatedMigrationContainer,
  DetectedMigrationAuthor,
  InspectMigrationResponse,
  MigrationFormat,
  MigrationHubApi,
  MigrationSummary,
  MigrationTargetModule,
  MigrationWorkspaceMember,
  PreparedMigrationUpload,
} from '../migration-types.ts';

import { createMemoryCard } from './block-ops.ts';
import { createMemoryBoard, type MemoryContainerContext } from './container-ops.ts';
import type { World } from './world.ts';

interface StagedMemoryUpload {
  readonly workspaceId: string;
  readonly userId: string;
  readonly file: File;
  readonly text: string;
  readonly inspection: InspectMigrationResponse;
}

const uploadsByWorld = new WeakMap<World, Map<string, StagedMemoryUpload>>();

function worldUploads(world: World): Map<string, StagedMemoryUpload> {
  let map = uploadsByWorld.get(world);
  if (!map) {
    map = new Map();
    uploadsByWorld.set(world, map);
  }
  return map;
}

function bridgeOf(format: MigrationFormat): {
  sourceProduct: string;
  conceptBridgeKey: ConceptBridgeKey;
  targetModules: readonly MigrationTargetModule[];
} {
  switch (format) {
    case 'notion':
      return {
        sourceProduct: 'Notion',
        conceptBridgeKey: 'notion',
        targetModules: ['wiki', 'board'],
      };
    case 'obsidian':
      return {
        sourceProduct: 'Obsidian / Markdown',
        conceptBridgeKey: 'obsidian',
        targetModules: ['wiki'],
      };
    case 'trello':
      return {
        sourceProduct: 'Trello',
        conceptBridgeKey: 'trello_jira_linear',
        targetModules: ['board'],
      };
    case 'document':
      return {
        sourceProduct: 'Microsoft Word / Hancom Office',
        conceptBridgeKey: 'confluence_office',
        targetModules: ['wiki'],
      };
    case 'spreadsheet':
      return {
        sourceProduct: 'Excel / CSV',
        conceptBridgeKey: 'spreadsheet_csv',
        targetModules: ['board'],
      };
    case 'anki':
      return {
        sourceProduct: 'Anki',
        conceptBridgeKey: 'academic_lms',
        targetModules: ['flashcards'],
      };
    case 'bibliography':
      return {
        sourceProduct: 'EndNote',
        conceptBridgeKey: 'academic_lms',
        targetModules: ['library'],
      };
    case 'common_cartridge':
      return {
        sourceProduct: 'Canvas / Moodle',
        conceptBridgeKey: 'academic_lms',
        targetModules: ['course'],
      };
    case 'fvoci':
      return {
        sourceProduct: 'fvoci Archive',
        conceptBridgeKey: 'fvoci',
        targetModules: ['board', 'wiki'],
      };
    default:
      return exportBridge(format);
  }
}

/** Another app's export: its product, its bridge and the one module it becomes. */
function exportBridge(format: ExportFormat): ReturnType<typeof bridgeOf> {
  const [sourceProduct, conceptBridgeKey, module] = EXPORTS[format];
  return { sourceProduct, conceptBridgeKey, targetModules: [module] };
}

const EXPORTS: Record<ExportFormat, [string, ConceptBridgeKey, MigrationTargetModule]> = {
  ics: ['iCalendar', 'trello_jira_linear', 'board'],
  todoist: ['Todoist', 'trello_jira_linear', 'board'],
  ticktick: ['TickTick', 'trello_jira_linear', 'board'],
  ms_todo: ['Microsoft To Do', 'trello_jira_linear', 'board'],
  dayone: ['Day One', 'evernote_keep_day_one', 'diary'],
  confluence: ['Confluence', 'confluence_office', 'wiki'],
  jira: ['Jira', 'trello_jira_linear', 'board'],
  linear: ['Linear', 'trello_jira_linear', 'board'],
  github: ['GitHub Issues', 'trello_jira_linear', 'board'],
  asana: ['Asana', 'trello_jira_linear', 'board'],
  evernote: ['Evernote', 'evernote_keep_day_one', 'wiki'],
  keep: ['Google Keep', 'evernote_keep_day_one', 'wiki'],
  bear: ['Bear', 'evernote_keep_day_one', 'wiki'],
  apple_notes: ['Apple Notes', 'evernote_keep_day_one', 'wiki'],
  logseq: ['Logseq', 'obsidian', 'wiki'],
  roam: ['Roam Research', 'obsidian', 'wiki'],
};

function detectMemoryFormat(fileName: string, text: string): MigrationFormat {
  const lower = fileName.toLowerCase();
  if (lower.endsWith('.fvoci')) return 'fvoci';
  if (lower.endsWith('.hwp') || lower.endsWith('.hwpx') || lower.endsWith('.docx')) {
    return 'document';
  }
  if (lower.endsWith('.xlsx') || lower.endsWith('.csv') || lower.endsWith('.tsv')) {
    return 'spreadsheet';
  }
  if (lower.endsWith('.apkg')) return 'anki';
  if (/\.(ics|ical)$/.test(lower)) return 'ics';
  if (lower.endsWith('.enex')) return 'evernote';
  if (/\.(bear2bk|textpack|textbundle)$/.test(lower)) return 'bear';
  if (lower.endsWith('.imscc')) return 'common_cartridge';
  if (/\.(xml|enw|bib|ris)$/.test(lower)) return 'bibliography';
  if (lower.endsWith('.json') || text.trimStart().startsWith('{')) return 'trello';
  if (lower.endsWith('.zip')) {
    return lower.includes('obsidian') || lower.includes('vault') ? 'obsidian' : 'notion';
  }
  throw new BackendError(400, { detail: 'unsupported migration format' });
}

function matchUsers(
  rawAuthors: readonly { key: string; name: string; email: string | null }[],
  members: readonly User[],
): DetectedMigrationAuthor[] {
  return rawAuthors.map((author) => {
    const lowerEmail = author.email?.toLowerCase();
    const normName = author.name.trim().toLowerCase();
    const matched = members.find(
      (member) =>
        (lowerEmail !== undefined && member.email.toLowerCase() === lowerEmail) ||
        member.displayName.trim().toLowerCase() === normName ||
        member.username.trim().toLowerCase() === normName,
    );
    return {
      externalKey: author.key,
      displayName: author.name,
      email: author.email,
      suggestedMemberId: matched?.id ?? null,
    };
  });
}

function invalidTrello(): BackendError {
  return new BackendError(400, { detail: 'invalid Trello JSON' });
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function recordOf(value: unknown): Record<string, unknown> {
  if (!isRecord(value)) throw invalidTrello();
  return value;
}

/** The objects of a list of the export: none where it has no such list. */
function recordsOf(value: unknown): Record<string, unknown>[] {
  if (value === undefined) return [];
  if (!Array.isArray(value)) throw invalidTrello();
  return value.map(recordOf);
}

function textOf(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined;
}

function parseTrelloPreview(
  text: string,
  members: readonly User[],
): {
  title: string;
  openCards: readonly string[];
  attachmentCount: number;
  authors: DetectedMigrationAuthor[];
} {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    throw invalidTrello();
  }
  const board = recordOf(parsed);
  const openCards = recordsOf(board.cards).filter((card) => card.closed !== true);
  const attachments = openCards.reduce(
    (sum, card) => sum + (Array.isArray(card.attachments) ? card.attachments.length : 0),
    0,
  );
  const rawAuthors = recordsOf(board.members)
    .map((member) => ({
      key: `trello:${textOf(member.id) ?? textOf(member.username) ?? 'member'}`,
      name: (textOf(member.fullName) ?? textOf(member.username) ?? '').trim(),
      email: textOf(member.email)?.trim() || null,
    }))
    .filter((author) => author.name.length > 0);
  return {
    title: textOf(board.name)?.trim() || 'Trello Import',
    openCards: openCards.map((card) => textOf(card.name)?.trim() || 'Untitled'),
    attachmentCount: attachments,
    authors: matchUsers(rawAuthors, members),
  };
}

export class MemoryMigrations implements MigrationHubApi {
  readonly #world: World;
  readonly #userId: string;
  readonly #workspaceUsers: (workspaceId: string) => Promise<User[]>;

  constructor(
    world: World,
    userId: string,
    workspaceUsers: (workspaceId: string) => Promise<User[]>,
  ) {
    this.#world = world;
    this.#userId = userId;
    this.#workspaceUsers = workspaceUsers;
  }

  async #activeMembers(workspaceId: string): Promise<User[]> {
    if (workspaceId === this.#world.workspace.id) {
      const out: User[] = [];
      for (const uid of this.#world.workspaceMembers) {
        if (this.#world.workspaceGuests.has(uid)) continue;
        const user = this.#world.users.get(uid);
        if (user) out.push(user);
      }
      return out;
    }
    const users = await this.#workspaceUsers(workspaceId);
    return users.filter((u) => !this.#world.workspaceGuests.has(u.id));
  }

  async uploadAndInspect(
    workspaceId: string,
    file: File,
    options?: UploadOptions,
  ): Promise<PreparedMigrationUpload> {
    options?.signal?.throwIfAborted();
    if (file.size === 0) {
      throw new BackendError(400, { detail: 'cannot inspect an empty file' });
    }
    const members = await this.#activeMembers(workspaceId);
    const availableMembers: MigrationWorkspaceMember[] = members.map((member) => ({
      id: member.id,
      username: member.username,
      displayName: member.displayName,
    }));
    const text = await file.text();
    options?.onProgress?.({ sentBytes: file.size, totalBytes: file.size });

    const format = detectMemoryFormat(file.name, text);
    const meta = bridgeOf(format);
    let estimatedItems = 1;
    let attachmentCount = 0;
    let detectedAuthors: DetectedMigrationAuthor[] = [];

    if (format === 'trello') {
      const trello = parseTrelloPreview(text, members);
      estimatedItems = Math.max(1, trello.openCards.length);
      attachmentCount = trello.attachmentCount;
      detectedAuthors = trello.authors;
    } else if (format === 'spreadsheet') {
      const lines = text.split(/\r?\n/).filter((line) => line.trim().length > 0);
      estimatedItems = Math.max(0, lines.length - 1);
    }

    const inspection: InspectMigrationResponse = {
      detectedFormat: format,
      sourceProduct: meta.sourceProduct,
      conceptBridgeKey: meta.conceptBridgeKey,
      targetModules: meta.targetModules,
      estimatedItems,
      attachmentCount,
      detectedAuthors,
      availableMembers,
      warnings: [],
    };
    const uploadId = createId('block');
    worldUploads(this.#world).set(uploadId, {
      workspaceId,
      userId: this.#userId,
      file,
      text,
      inspection,
    });
    return {
      uploadId,
      fileName: file.name,
      fileBytes: file.size,
      inspection,
    };
  }

  async commit(
    workspaceId: string,
    input: CommitMigrationInput,
    signal?: AbortSignal,
  ): Promise<CommitMigrationResponse> {
    signal?.throwIfAborted();
    const store = worldUploads(this.#world);
    const staged = store.get(input.uploadId);
    if (staged?.workspaceId !== workspaceId || staged.userId !== this.#userId) {
      throw new BackendError(404, { detail: 'upload not found' });
    }
    const members = await this.#activeMembers(workspaceId);
    const memberIds = new Set(members.map((u) => u.id));
    for (const targetId of Object.values(input.authorMap ?? {})) {
      if (targetId && !memberIds.has(targetId)) {
        throw new BackendError(400, {
          detail: 'mapped author is not an active member of this workspace',
          errors: [
            {
              pointer: '/authorMap',
              reason: 'invalid',
              detail: 'mapped author is not an active member of this workspace',
            },
          ],
        });
      }
    }
    store.delete(input.uploadId);

    const format = input.format ?? staged.inspection.detectedFormat;
    if (format !== 'trello') {
      // It previews the other formats, but reads only Trello's JSON to make anything of.
      throw new BackendError(422, { detail: 'the memory backend imports Trello JSON only' });
    }
    const meta = bridgeOf(format);
    const trello = parseTrelloPreview(staged.text, members);
    const title = trello.title;
    const kind = 'board';

    const duplicate =
      input.skipDuplicates === true &&
      Array.from(this.#world.containers.values()).some(
        (c) =>
          c.workspaceId === workspaceId &&
          c.kind === kind &&
          c.title.trim().toLowerCase() === title.trim().toLowerCase(),
      );

    if (duplicate) {
      const skippedSummary: MigrationSummary = {
        format,
        imported: { boards: 0, wikis: 0, cards: 0, pages: 0, comments: 0, files: 0 },
        membersLeftOut: 0,
        containerIds: [],
        skipped: [
          {
            code: 'unsupported_entry_skipped',
            item: title,
            reason: 'skipped duplicate container with matching title in this workspace',
          },
        ],
        warnings: [],
      };
      return {
        summary: skippedSummary,
        createdContainers: [],
        detectedFormat: format,
        sourceProduct: meta.sourceProduct,
        conceptBridgeKey: meta.conceptBridgeKey,
      };
    }

    return persistMemoryTrello(
      { world: this.#world, userId: this.#userId },
      workspaceId,
      trello,
      staged.inspection.warnings,
    );
  }

  discardUpload(_workspaceId: string, uploadId: string): Promise<void> {
    worldUploads(this.#world).delete(uploadId);
    return Promise.resolve();
  }
}

/** Makes the board and its open cards as a board is made here, and counts what it made. */
function persistMemoryTrello(
  ctx: MemoryContainerContext,
  workspaceId: string,
  trello: { readonly title: string; readonly openCards: readonly string[] },
  warnings: InspectMigrationResponse['warnings'],
): CommitMigrationResponse {
  const meta = bridgeOf('trello');
  const { board } = createMemoryBoard(
    ctx,
    workspaceId,
    { title: trello.title, scaffold: true },
    { title: '', fields: createBoardView().fields },
  );
  const cards = trello.openCards.map((title) => createMemoryCard(ctx, board.id, { title }));
  const created: CreatedMigrationContainer = {
    id: board.id,
    kind: 'board',
    title: board.title,
    path: `/w/${encodeURIComponent(workspaceId)}/boards/${encodeURIComponent(board.id)}`,
  };
  const summary: MigrationSummary = {
    format: 'trello',
    imported: { boards: 1, wikis: 0, cards: cards.length, pages: 0, comments: 0, files: 0 },
    membersLeftOut: 0,
    containerIds: [board.id],
    skipped: [],
    warnings,
  };
  return {
    summary,
    createdContainers: [created],
    detectedFormat: 'trello',
    sourceProduct: meta.sourceProduct,
    conceptBridgeKey: meta.conceptBridgeKey,
  };
}
