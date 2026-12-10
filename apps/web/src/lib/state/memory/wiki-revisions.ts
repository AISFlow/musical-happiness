/**
 * Lazy in-memory implementation of wiki revision line diffing, ELN SHA-256 revision
 * sealing, reviewer/PI counter-sign, verification receipts, and 1-click starter templates
 * for Vitest UI tests and offline demos.
 */
import { createId, type Container, type ContainerVisibility } from '../../logic/wire.ts';
import { BackendError } from '../backend.ts';
import type {
  DownloadedReceipt,
  SealVerification,
  StarterTemplateCreated,
  StarterTemplatePreset,
  StarterTemplates,
  WikiDiffLine,
  WikiRevisionDiff,
  WikiRevisions,
  WikiRevisionSeal,
} from '../wiki-revisions-types.ts';

import type { World } from './world.ts';

function plainLines(body: unknown): string[] {
  const out: string[] = [];
  const visit = (node: unknown): void => {
    if (!node || typeof node !== 'object') return;
    const record = node as { type?: string; text?: string; content?: unknown[] };
    if (record.type === 'paragraph' || record.type === 'heading') {
      const parts: string[] = [];
      const collect = (child: unknown): void => {
        if (!child || typeof child !== 'object') return;
        const c = child as { text?: string; content?: unknown[] };
        if (typeof c.text === 'string') parts.push(c.text);
        if (Array.isArray(c.content)) c.content.forEach(collect);
      };
      collect(record);
      out.push(parts.join(''));
      return;
    }
    if (Array.isArray(record.content)) record.content.forEach(visit);
  };
  visit(body);
  return out;
}

function deterministicHex(seed: string): string {
  let h1 = 0x811c9dc5;
  let h2 = 0x9e3779b9;
  for (let i = 0; i < seed.length; i += 1) {
    const ch = seed.charCodeAt(i);
    h1 = Math.imul(h1 ^ ch, 0x01000193) >>> 0;
    h2 = Math.imul(h2 ^ (ch + i), 0x85ebca6b) >>> 0;
  }
  const chunk = `${h1.toString(16).padStart(8, '0')}${h2.toString(16).padStart(8, '0')}`;
  return chunk.repeat(4);
}

const sealsByWorld = new WeakMap<World, Map<string, WikiRevisionSeal>>();

function worldSeals(world: World): Map<string, WikiRevisionSeal> {
  let map = sealsByWorld.get(world);
  if (!map) {
    map = new Map();
    sealsByWorld.set(world, map);
  }
  return map;
}

function sealKey(pageId: string, version: number): string {
  return `${pageId}:${version}`;
}

/** Counts recorded ELN seals for `blockId` in `world`. */
export function sealCountOf(world: World, blockId: string): number {
  const map = sealsByWorld.get(world);
  if (!map) return 0;
  let count = 0;
  const prefix = `${blockId}:`;
  for (const key of map.keys()) {
    if (key.startsWith(prefix)) count += 1;
  }
  return count;
}

export class MemoryWikiRevisions implements WikiRevisions {
  readonly #world: World;
  readonly #userId: string;

  constructor(world: World, userId: string) {
    this.#world = world;
    this.#userId = userId;
  }

  diff(
    _wikiId: string,
    pageId: string,
    fromVersion: number,
    toVersion: number,
  ): Promise<WikiRevisionDiff> {
    const list = this.#world.bodyVersions.get(pageId)?.versions ?? [];
    const fromEntry = list.find((v) => v.version === fromVersion);
    const toEntry = list.find((v) => v.version === toVersion);
    if (!fromEntry || !toEntry) {
      return Promise.reject(new BackendError(404, { detail: 'version not found' }));
    }
    const oldLines = plainLines(fromEntry.body);
    const newLines = plainLines(toEntry.body);
    const lines: WikiDiffLine[] = [];
    let addedLines = 0;
    let removedLines = 0;
    let oldLine = 1;
    let newLine = 1;
    const maxLen = Math.max(oldLines.length, newLines.length);
    for (let i = 0; i < maxLen; i += 1) {
      const a = oldLines[i];
      const b = newLines[i];
      if (a === b && a !== undefined) {
        lines.push({ kind: 'equal', fromLine: oldLine, toLine: newLine, text: a });
        oldLine += 1;
        newLine += 1;
      } else {
        if (a !== undefined) {
          lines.push({ kind: 'removed', fromLine: oldLine, toLine: null, text: a });
          oldLine += 1;
          removedLines += 1;
        }
        if (b !== undefined) {
          lines.push({ kind: 'added', fromLine: null, toLine: newLine, text: b });
          newLine += 1;
          addedLines += 1;
        }
      }
    }
    return Promise.resolve({
      fromVersion,
      toVersion,
      truncated: false,
      addedLines,
      removedLines,
      hunks:
        lines.length === 0
          ? []
          : [
              {
                fromStart: 1,
                fromCount: oldLines.length,
                toStart: 1,
                toCount: newLines.length,
                lines,
              },
            ],
    });
  }

  listSeals(_wikiId: string, pageId: string): Promise<WikiRevisionSeal[]> {
    const found: WikiRevisionSeal[] = [];
    for (const seal of worldSeals(this.#world).values()) {
      if (seal.pageId === pageId) found.push(structuredClone(seal));
    }
    found.sort((a, b) => b.version - a.version);
    return Promise.resolve(found);
  }

  seal(wikiId: string, pageId: string, version: number, note: string): Promise<WikiRevisionSeal> {
    const trimmed = note.trim();
    if (trimmed.length > 500) {
      return Promise.reject(new BackendError(400, { detail: 'note exceeds 500 characters' }));
    }
    const key = sealKey(pageId, version);
    const map = worldSeals(this.#world);
    if (map.has(key)) {
      return Promise.reject(
        new BackendError(409, { detail: 'this wiki revision is already sealed' }),
      );
    }
    const list = this.#world.bodyVersions.get(pageId)?.versions ?? [];
    const entry = list.find((v) => v.version === version);
    if (!entry) return Promise.reject(new BackendError(404, { detail: 'version not found' }));
    const sealedAt = Date.now();
    const contentSha256 = deterministicHex(
      `${plainLines(entry.body).join('\n')}|${sealedAt}|${this.#userId}`,
    );
    const created: WikiRevisionSeal = {
      id: createId('block'),
      wikiId,
      pageId,
      version,
      contentSha256,
      attachments: [],
      sealedBy: this.#userId,
      sealedAt,
      note: trimmed,
      signOffs: [],
    };
    map.set(key, created);
    return Promise.resolve(structuredClone(created));
  }

  verifySeal(_wikiId: string, pageId: string, version: number): Promise<SealVerification> {
    const seal = worldSeals(this.#world).get(sealKey(pageId, version));
    if (!seal) return Promise.reject(new BackendError(404, { detail: 'seal not found' }));
    return Promise.resolve({
      verified: true,
      expectedSha256: seal.contentSha256,
      computedSha256: seal.contentSha256,
      digestAlgorithm: 'SHA-256',
      digestVersion: 'fvoci-eln-seal-v2',
      sealedAtRfc3339: new Date(seal.sealedAt).toISOString(),
      attachmentCount: seal.attachments.length,
      missingAttachments: [],
      seal: structuredClone(seal),
    });
  }

  counterSign(
    _wikiId: string,
    pageId: string,
    version: number,
    note: string,
  ): Promise<WikiRevisionSeal> {
    const map = worldSeals(this.#world);
    const seal = map.get(sealKey(pageId, version));
    if (!seal) return Promise.reject(new BackendError(404, { detail: 'seal not found' }));
    if (seal.sealedBy === this.#userId) {
      return Promise.reject(
        new BackendError(403, {
          detail: 'the sealing author cannot counter-sign their own revision seal',
        }),
      );
    }
    if (seal.signOffs.some((s) => s.reviewerId === this.#userId)) {
      return Promise.reject(
        new BackendError(409, {
          detail: 'this reviewer has already counter-signed this revision seal',
        }),
      );
    }
    seal.signOffs.push({
      id: createId('block'),
      reviewerId: this.#userId,
      signedAt: Date.now(),
      note: note.trim(),
    });
    return Promise.resolve(structuredClone(seal));
  }

  downloadReceipt(_wikiId: string, pageId: string, version: number): Promise<DownloadedReceipt> {
    const seal = worldSeals(this.#world).get(sealKey(pageId, version));
    if (!seal) return Promise.reject(new BackendError(404, { detail: 'seal not found' }));
    const html = `<!DOCTYPE html><html><body><h1>ELN Seal Receipt</h1><p>${seal.contentSha256}</p></body></html>`;
    return Promise.resolve({
      bytes: new Blob([html], { type: 'text/html; charset=utf-8' }),
      name: `eln-seal-v${version}.html`,
    });
  }
}

export class MemoryStarterTemplates implements StarterTemplates {
  readonly #world: World;
  readonly #userId: string;

  constructor(world: World, userId: string) {
    this.#world = world;
    this.#userId = userId;
  }

  create(
    workspaceId: string,
    preset: StarterTemplatePreset,
    visibility: ContainerVisibility = 'private',
  ): Promise<StarterTemplateCreated> {
    const isPersonal = Array.from(this.#world.ownSpaces.values()).some(
      (ws) => ws.id === workspaceId,
    );
    if (preset === 'irb_recruitment' && isPersonal) {
      return Promise.reject(
        new BackendError(403, {
          detail: 'IRB recruitment starter template requires a shared workspace',
        }),
      );
    }
    const now = Date.now();
    const titles: Record<StarterTemplatePreset, [string, string]> = {
      edu_lab_seminar: ['EDU Lab Seminar Schedule', 'EDU Lab Wiki & Reading Group'],
      irb_recruitment: ['IRB Participant Screening', 'IRB Protocol & Consent Guide'],
      team_project: ['TEAM Project Sprint Board', 'TEAM Decisions & Runbook Wiki'],
    };
    const [boardTitle, wikiTitle] = titles[preset];
    const make = (kind: 'board' | 'wiki', title: string): Container => {
      const c: Container = {
        id: createId('board'),
        workspaceId,
        kind,
        title,
        description: '',
        showDescription: false,
        icon: '',
        visibility,
        minimumRole: '',
        isTemplate: false,
        isBuiltin: false,
        templateVersion: 0,
        cardProperties: [],
        properties: {},
        createdBy: this.#userId,
        modifiedBy: this.#userId,
        createdAt: now,
        updatedAt: now,
      };
      this.#world.containers.set(c.id, c);
      this.#world.members.set(c.id, [
        { containerId: c.id, userId: this.#userId, role: 'admin', synthetic: false },
      ]);
      return c;
    };
    const board = make('board', boardTitle);
    const wiki = make('wiki', wikiTitle);
    return Promise.resolve({
      preset,
      containers: [board, wiki],
      form: null,
    });
  }
}
