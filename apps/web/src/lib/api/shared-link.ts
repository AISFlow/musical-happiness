/** A public link: the one container it opens, and its token, which every request of its reader carries. */
import { BackendError } from '../state/backend.ts';

import type { ApiPath, Http } from './http.ts';

/** A path of the shared container's, as the contract writes it after `/api/v1/shared/{containerId}`. */
type SharedPath = ApiPath extends infer P
  ? P extends `/api/v1/shared/{containerId}${infer Rest}`
    ? Rest
    : never
  : never;

export class SharedLink {
  readonly containerId: string;
  readonly readToken: string;
  readonly #http: Http;

  constructor(http: Http, containerId: string, readToken: string) {
    this.#http = http;
    this.containerId = containerId;
    this.readToken = readToken;
  }

  /** Only the link's board or wiki is there: another is as one that does not exist. */
  only(containerId: string): void {
    if (containerId !== this.containerId)
      throw new BackendError(404, { detail: 'board not found' });
  }

  /** Every address of the reader's is made here: the container's, with the token. */
  read<T>(
    path: SharedPath,
    params: Record<string, string> = {},
    query: Record<string, string | number> = {},
  ): Promise<T> {
    return this.#http.request<T>(
      `/api/v1/shared/{containerId}${path}`,
      { containerId: this.containerId, ...params },
      { query: { ...query, readToken: this.readToken } },
    );
  }
}
