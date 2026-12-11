/** WebDAV device tokens over HTTP (`/api/v1/users/me/dav-tokens`). */
import type { DavToken, DavTokens, IssuedDavToken, NewDavToken } from '../state/dav-tokens.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';

const MINE = '/api/v1/users/me/dav-tokens';

function davTokenOf(token: Schemas['DavToken']): DavToken {
  return {
    id: token.id,
    userId: token.userId,
    orgId: token.orgId,
    orgName: token.orgName,
    workspaceId: token.workspaceId ?? undefined,
    workspaceName: token.workspaceName ?? undefined,
    name: token.name,
    tokenPrefix: token.tokenPrefix,
    scopes: token.scopes,
    access: token.access,
    createdAt: token.createdAt,
    expiresAt: token.expiresAt ?? undefined,
    lastUsedAt: token.lastUsedAt ?? undefined,
  };
}

/** HTTP client for the signed-in user's WebDAV and library-sync device tokens. */
export class ServerDavTokens implements DavTokens {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  async list(): Promise<DavToken[]> {
    return (await this.#http.request<Schemas['DavToken'][]>(MINE)).map(davTokenOf);
  }

  async issue(token: NewDavToken): Promise<IssuedDavToken> {
    const json: Schemas['NewDavToken'] = {
      name: token.name,
      scopes: token.scopes,
      ...(token.access ? { access: token.access } : {}),
      ...(token.orgId ? { orgId: token.orgId } : {}),
      ...(token.workspaceId ? { workspaceId: token.workspaceId } : {}),
      ...(token.expiresInDays !== undefined ? { expiresInDays: token.expiresInDays } : {}),
    };
    const issued = await this.#http.request<Schemas['IssuedDavToken']>(
      MINE,
      {},
      { method: 'POST', json },
    );
    return { token: issued.token, davToken: davTokenOf(issued.davToken) };
  }

  async revoke(tokenId: string): Promise<void> {
    await this.#http.request(
      '/api/v1/users/me/dav-tokens/{tokenId}',
      { tokenId },
      { method: 'DELETE' },
    );
  }
}
