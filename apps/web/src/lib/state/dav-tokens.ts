/**
 * User-managed WebDAV and library-sync device tokens (`fvoci_dav_…`): used as the HTTP
 * Basic password for Finder, Windows WebClient, Zotero, and rclone mounts. The raw secret
 * is shown once on issuance; the list displays only its non-secret prefix and metadata.
 */

/** Capabilities granted by a WebDAV device token. */
export type DavTokenScope = 'dav' | 'library_sync';

/** Whether a WebDAV device token may write or only read under `/dav/…`. */
export type DavTokenAccess = 'read_only' | 'read_write';

/** Active device token metadata returned by `GET /api/v1/users/me/dav-tokens`. */
export interface DavToken {
  id: string;
  userId: string;
  orgId: string;
  orgName: string;
  workspaceId?: string | undefined;
  workspaceName?: string | undefined;
  name: string;
  tokenPrefix: string;
  scopes: DavTokenScope[];
  access: DavTokenAccess;
  createdAt: number;
  expiresAt?: number | undefined;
  lastUsedAt?: number | undefined;
}

/** Input payload for issuing a WebDAV device token. */
export interface NewDavToken {
  name: string;
  orgId?: string | undefined;
  workspaceId?: string | undefined;
  scopes: DavTokenScope[];
  access?: DavTokenAccess | undefined;
  expiresInDays?: number | undefined;
}

/** One-time issuance answer containing the raw secret (`token`) and stored metadata. */
export interface IssuedDavToken {
  token: string;
  davToken: DavToken;
}

export interface DavTokens {
  /** Active device tokens owned by the signed-in user, newest first. */
  list(): Promise<DavToken[]>;
  /** Issues a new device token and returns its raw secret once. */
  issue(token: NewDavToken): Promise<IssuedDavToken>;
  /** Immediately revokes a device token; 404 if missing or already revoked. */
  revoke(tokenId: string): Promise<void>;
}
