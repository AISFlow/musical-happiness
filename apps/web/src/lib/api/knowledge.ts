/**
 * What pages say of themselves and of each other, on the server
 * (`getPageProperties`, `putPageProperties`, `createPageFromStub`,
 * `getUnlinkedMentions`, `linkUnlinkedMention`, `queryNotes`,
 * `exportCanvas`, `importCanvas`, `exportObsidianVault`).
 */
import type { DownloadedFile, DownloadOptions } from '../state/backend.ts';
import type {
  CanvasImported,
  Knowledge,
  NoteQuery,
  NotesFound,
  PageFrontmatter,
  StubPageMade,
  UnlinkedMention,
} from '../state/knowledge-types.ts';
import type { LinkedBlock } from '../state/references.ts';

import type { RequestOptions } from './http.ts';
import type { WorkspacePath } from './requests.ts';

/** A request under the workspace `workspaceId`, or that of the container the parameters name. */
type Ask = <T>(
  path: WorkspacePath,
  params: Record<string, string>,
  options: RequestOptions,
  workspaceId?: string,
) => Promise<T>;

/** The download of what a path under the workspace of the container `containerId` gives. */
type Download = (
  path: WorkspacePath,
  params: Record<string, string>,
  fallbackName: string,
  options?: DownloadOptions,
) => Promise<DownloadedFile>;

/** What `createPageFromStub` answers, of what this needs. */
interface StubAnswer {
  page: { id: string; title: string };
  created: boolean;
  resolvedStubs: number;
  linkedSources: number;
}

export class ServerKnowledge implements Knowledge {
  readonly #ask: Ask;
  readonly #download: Download;

  constructor(ask: Ask, download: Download) {
    this.#ask = ask;
    this.#download = download;
  }

  properties(wikiId: string, pageId: string): Promise<PageFrontmatter> {
    return this.#ask(
      '/wikis/{wikiId}/pages/{pageId}/properties',
      { containerId: wikiId, wikiId, pageId },
      {},
    );
  }

  putProperties(
    wikiId: string,
    pageId: string,
    written: PageFrontmatter,
  ): Promise<PageFrontmatter> {
    return this.#ask(
      '/wikis/{wikiId}/pages/{pageId}/properties',
      { containerId: wikiId, wikiId, pageId },
      { method: 'PUT', json: written },
    );
  }

  async pageFromStub(wikiId: string, title: string): Promise<StubPageMade> {
    const made = await this.#ask<StubAnswer>(
      '/wikis/{wikiId}/pages/from-stub',
      { containerId: wikiId, wikiId },
      { method: 'POST', json: { title } },
    );
    return {
      pageId: made.page.id,
      title: made.page.title,
      created: made.created,
      resolvedStubs: made.resolvedStubs,
      linkedSources: made.linkedSources,
    };
  }

  unlinkedMentions(workspaceId: string, blockId: string): Promise<UnlinkedMention[]> {
    return this.#ask('/blocks/{blockId}/unlinked-mentions', { blockId }, {}, workspaceId);
  }

  linkMention(
    workspaceId: string,
    blockId: string,
    sourceId: string,
    term: string,
  ): Promise<LinkedBlock> {
    return this.#ask(
      '/blocks/{blockId}/unlinked-mentions/link',
      { blockId },
      { method: 'POST', json: { sourceId, term } },
      workspaceId,
    );
  }

  queryNotes(workspaceId: string, query: NoteQuery, signal?: AbortSignal): Promise<NotesFound> {
    const options: RequestOptions = { method: 'POST', json: query, reads: true };
    return this.#ask('/notes/query', {}, signal ? { ...options, signal } : options, workspaceId);
  }

  exportCanvas(boardId: string, viewId: string): Promise<DownloadedFile> {
    return this.#download(
      '/boards/{boardId}/views/{viewId}/export-canvas',
      { containerId: boardId, boardId, viewId },
      'canvas.canvas',
    );
  }

  importCanvas(boardId: string, viewId: string | undefined, canvas: Blob): Promise<CanvasImported> {
    return this.#ask(
      '/boards/{boardId}/import-canvas',
      { containerId: boardId, boardId },
      {
        method: 'POST',
        bytes: canvas,
        headers: { 'Content-Type': 'application/json' },
        query: { viewId },
      },
    );
  }

  readonly exportVault = (wikiId: string, options?: DownloadOptions): Promise<DownloadedFile> =>
    this.#download(
      '/wikis/{wikiId}/export-obsidian.zip',
      { containerId: wikiId, wikiId },
      'obsidian.zip',
      options,
    );
}
