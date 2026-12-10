/**
 * A published site (`/s/{slug}`) on the server: what anybody reads and finds of it
 * without a session (`getPublicSite`, `getPublicSitePage`, `searchPublicSite`, the
 * files of `getPublicSiteFile`), and what a reader who is signed in does with it:
 * their workspaces, and a copy of the site into one (`clonePublicSite`).
 *
 * The reads go without cookies, as an intake form's do: what a site shows is the
 * same whoever reads it. Only the copy and the workspaces it may go to are asked
 * with the session.
 */
import { buildUrl } from '../logic/urls.ts';
import {
  SITE_SEARCH_MAX_CHARS,
  type SiteHit,
  type SitePage,
  type SiteReader,
  type SiteShell,
  type SiteTarget,
} from '../state/site-reader.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';

export class PublicSiteReader implements SiteReader {
  readonly #reads: Http;
  readonly #session: Http;
  readonly #basePath: string;

  /** `reads` sends no cookies; `session` sends the session's. */
  constructor(reads: Http, session: Http, basePath: string) {
    this.#reads = reads;
    this.#session = session;
    this.#basePath = basePath;
  }

  shell(slug: string, signal?: AbortSignal): Promise<SiteShell> {
    return this.#reads.request<Schemas['PublicSiteShell']>(
      '/api/v1/public/sites/{slug}',
      { slug },
      signal ? { signal } : {},
    );
  }

  page(slug: string, pageId: string, signal?: AbortSignal): Promise<SitePage> {
    return this.#reads.request<Schemas['Page']>(
      '/api/v1/public/sites/{slug}/pages/{pageId}',
      { slug, pageId },
      signal ? { signal } : {},
    );
  }

  search(slug: string, q: string, signal?: AbortSignal): Promise<SiteHit[]> {
    return this.#reads.request<Schemas['PublicSiteHit'][]>(
      '/api/v1/public/sites/{slug}/search',
      { slug },
      { query: { q: q.slice(0, SITE_SEARCH_MAX_CHARS) }, ...(signal ? { signal } : {}) },
    );
  }

  fileUrl(slug: string, fileId: string): string {
    const path = `/api/v1/public/sites/${encodeURIComponent(slug)}/files/${encodeURIComponent(fileId)}`;
    return buildUrl(path, this.#basePath);
  }

  async targets(): Promise<SiteTarget[] | undefined> {
    try {
      const workspaces = await this.#session.request<Schemas['UserWorkspace'][]>(
        '/api/v1/users/me/workspaces',
      );
      return workspaces
        .filter((workspace) => workspace.role !== 'guest')
        .map(({ id, name, kind }) => ({ id, name, kind: kind === 'personal' ? kind : 'shared' }));
    } catch (error) {
      if (isSignedOut(error)) return undefined;
      throw error;
    }
  }

  async clone(slug: string, workspaceId: string): Promise<string> {
    const json: Schemas['PublicSiteCloneRequest'] = { workspaceId };
    const copied = await this.#session.request<Schemas['CopiedContainerResult']>(
      '/api/v1/public/sites/{slug}/clone',
      { slug },
      { method: 'POST', json },
    );
    return copied.container.id;
  }
}

function isSignedOut(error: unknown): boolean {
  return typeof error === 'object' && error !== null && 'status' in error && error.status === 401;
}
