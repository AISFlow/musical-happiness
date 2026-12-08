/**
 * Lazy in-memory implementation of `MigrationHubApi` for Vitest unit tests and
 * non-live Playwright runs (`+0 B` in pre-auth/shell/board/wiki chunks).
 */
import { createId, type Container } from '../../logic/wire.ts';
import { BackendError, type UploadOptions, type User } from '../backend.ts';
import type {
  CommitMigrationInput,
  CommitMigrationResponse,
  ConceptBridgeKey,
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
    default:
      return {
        sourceProduct: 'fvoci Archive',
        conceptBridgeKey: 'fvoci',
        targetModules: ['board', 'wiki'],
      };
  }
}

function detectMemoryFormat(fileName: string, text: string): MigrationFormat {
  const lower = fileName.toLowerCase();
  if (lower.endsWith('.fvoci')) return 'fvoci';
  if (lower.endsWith('.hwp') || lower.endsWith('.hwpx') || lower.endsWith('.docx')) {
    return 'document';
  }
  if (lower.endsWith('.xlsx') || lower.endsWith('.csv') || lower.endsWith('.tsv')) {
    return 'spreadsheet';
  }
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

function parseTrelloPreview(
  text: string,
  members: readonly User[],
): {
  title: string;
  estimatedItems: number;
  attachmentCount: number;
  authors: DetectedMigrationAuthor[];
} {
  let parsed: {
    name?: string;
    cards?: { name?: string; closed?: boolean; attachments?: unknown[] }[];
    members?: { id?: string; fullName?: string; username?: string; email?: string }[];
  };
  try {
    parsed = JSON.parse(text) as typeof parsed;
  } catch {
    throw new BackendError(400, { detail: 'invalid Trello JSON' });
  }
  const openCards = (parsed.cards ?? []).filter((c) => !c.closed);
  const attachments = openCards.reduce((sum, c) => sum + (c.attachments?.length ?? 0), 0);
  const rawAuthors = (parsed.members ?? [])
    .map((m) => ({
      key: `trello:${m.id ?? m.username ?? 'member'}`,
      name: (m.fullName ?? m.username ?? '').trim(),
      email: m.email?.trim() || null,
    }))
    .filter((a) => a.name.length > 0);
  return {
    title: parsed.name?.trim() || 'Trello Import',
    estimatedItems: Math.max(1, openCards.length),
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
      estimatedItems = trello.estimatedItems;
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
    const meta = bridgeOf(format);
    const stem = staged.file.name.replace(/\.[^.]+$/, '').trim() || meta.sourceProduct;
    const title = format === 'trello' ? parseTrelloPreview(staged.text, members).title : stem;
    const kind =
      format === 'trello' || format === 'spreadsheet' || format === 'fvoci' ? 'board' : 'wiki';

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

    return persistMemoryContainer(this.#world, this.#userId, workspaceId, format, title, staged);
  }

  discardUpload(_workspaceId: string, uploadId: string): Promise<void> {
    worldUploads(this.#world).delete(uploadId);
    return Promise.resolve();
  }
}

function persistMemoryContainer(
  world: World,
  userId: string,
  workspaceId: string,
  format: MigrationFormat,
  title: string,
  staged: StagedMemoryUpload,
): CommitMigrationResponse {
  const meta = bridgeOf(format);
  const kind =
    format === 'trello' || format === 'spreadsheet' || format === 'fvoci' ? 'board' : 'wiki';
  const now = Date.now();
  const container: Container = {
    id: createId('board'),
    workspaceId,
    kind,
    title,
    description: '',
    showDescription: false,
    icon: '',
    visibility: 'private',
    minimumRole: 'editor',
    isTemplate: false,
    isBuiltin: false,
    templateVersion: 0,
    cardProperties: [],
    properties: {},
    createdBy: userId,
    modifiedBy: userId,
    createdAt: now,
    updatedAt: now,
  };
  world.containers.set(container.id, container);
  world.members.set(container.id, [
    { containerId: container.id, userId, role: 'admin', synthetic: false },
  ]);

  const section = kind === 'wiki' ? 'wikis' : 'boards';
  const created: CreatedMigrationContainer = {
    id: container.id,
    kind,
    title: container.title,
    path: `/w/${encodeURIComponent(workspaceId)}/${section}/${encodeURIComponent(container.id)}`,
  };
  const items = Math.max(1, staged.inspection.estimatedItems);
  const summary: MigrationSummary = {
    format,
    imported: {
      boards: kind === 'board' ? 1 : 0,
      wikis: kind === 'wiki' ? 1 : 0,
      cards: kind === 'board' ? items : 0,
      pages: kind === 'wiki' ? items : 0,
      comments: 0,
      files: staged.inspection.attachmentCount,
    },
    membersLeftOut: 0,
    containerIds: [container.id],
    skipped: [],
    warnings: staged.inspection.warnings,
  };
  return {
    summary,
    createdContainers: [created],
    detectedFormat: format,
    sourceProduct: meta.sourceProduct,
    conceptBridgeKey: meta.conceptBridgeKey,
  };
}
