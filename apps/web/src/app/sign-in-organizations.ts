/**
 * The reader's organizations that sign in through a provider: what the
 * connected sign-ins of the settings offer to connect, each once, whichever
 * of its workspaces the reader is in. One whose provider is off, or that has
 * none, is left out; one whose sign-in could not be read is counted apart
 * (`unread`), so that a reader is told it was not read rather than that it has
 * no provider.
 */
import type { LegalLinks } from '$lib/logic/legal-links.ts';
import {
  isOwnSpace,
  type Account,
  type LoginOptions,
  type SignInChoices,
  type SignInOrganization,
  type WorkspaceInfo,
} from '$lib/state/backend.ts';
import { safeOidcAuthorizationUrl } from '$lib/state/oidc.ts';

/** Default per-organization deadline before a stalled lookup is counted as unread. */
export const SIGN_IN_LOOKUP_TIMEOUT_MS = 10_000;

export interface SignInLookupOptions {
  /** Maximum milliseconds to wait for each organization's login options before treating it as unread. */
  timeoutMs?: number;
  /** Cancels waiting on in-flight lookups (for example on retry or unmount). */
  signal?: AbortSignal;
}

function withDeadline<T>(lookup: Promise<T>, timeoutMs: number, signal?: AbortSignal): Promise<T> {
  if (signal?.aborted) {
    // dropped: the lookup was aborted before awaiting and is already counted as unread.
    void lookup.then(
      () => undefined,
      () => undefined,
    );
    return Promise.reject(new Error('sign-in lookup aborted'));
  }
  return new Promise<T>((resolve, reject) => {
    let settled = false;
    const finish = (settle: () => void) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      signal?.removeEventListener('abort', onAbort);
      settle();
    };
    const onAbort = () => {
      finish(() => {
        reject(new Error('sign-in lookup aborted'));
      });
    };
    const timer = setTimeout(() => {
      finish(() => {
        reject(new Error('sign-in lookup timed out'));
      });
    }, timeoutMs);
    signal?.addEventListener('abort', onAbort, { once: true });
    lookup.then(
      (value) => {
        finish(() => {
          resolve(value);
        });
      },
      (error: unknown) => {
        finish(() => {
          reject(error instanceof Error ? error : new Error('sign-in lookup failed'));
        });
      },
    );
  });
}

export async function signInChoices(
  workspaces: readonly WorkspaceInfo[],
  loginOptions: (orgId: string) => Promise<LoginOptions>,
  options?: SignInLookupOptions,
): Promise<SignInChoices> {
  // An organization once, by the workspaces of it the reader is in: those are the
  // names they know it by. Its own name stands in where none of them has one.
  const titles = new Map<string, string[]>();
  for (const workspace of workspaces) {
    // The reader's own space has no sign-in of its own.
    if (workspace.orgId === undefined || isOwnSpace(workspace)) continue;
    const known = titles.get(workspace.orgId) ?? [];
    titles.set(workspace.orgId, workspace.title ? [...known, workspace.title] : known);
  }
  const timeoutMs = options?.timeoutMs ?? SIGN_IN_LOOKUP_TIMEOUT_MS;
  const signal = options?.signal;
  const read = await Promise.allSettled(
    [...titles].map(async ([orgId, known]) => {
      if (signal?.aborted) throw new Error('sign-in lookup aborted');
      const result = await withDeadline(
        Promise.resolve().then(() => loginOptions(orgId)),
        timeoutMs,
        signal,
      );
      const organization = result.organization;
      if (!organization?.oidc) return undefined;
      return { orgId, name: known.join(', ') || organization.name || orgId };
    }),
  );
  const organizations: SignInOrganization[] = [];
  let unread = 0;
  for (const one of read) {
    // Counted, not shown: the reader is told that some could not be read.
    if (one.status === 'rejected') unread += 1;
    else if (one.value) organizations.push(one.value);
  }
  return { organizations, unread };
}

/**
 * The organizations of {@link signInChoices} that could be read, for what offers
 * the ones it can and needs no word of the others: the connected sign-ins, which
 * show their own failures, and the password notice's one way back.
 */
export async function signInOrganizations(
  workspaces: readonly WorkspaceInfo[],
  loginOptions: (orgId: string) => Promise<LoginOptions>,
): Promise<SignInOrganization[]> {
  // dropped: how many could not be read; those offer nothing either way.
  return (await signInChoices(workspaces, loginOptions)).organizations;
}

/**
 * What the sign-in page does through the account of the backend: what it reads
 * of the server and the pages of its terms, the start of a sign-in through an
 * organization's provider (`toProvider`, which sends the browser there), and
 * the two ends of a sign-in that is held while the organization moves to
 * another provider. `home` is the address of the app, where the browser goes
 * on signed in.
 */
export function signInWays(
  account: Account | undefined,
  toProvider: (orgId: string) => Promise<void>,
  home: string,
): {
  optionsOf: (orgId: string | undefined) => Promise<LoginOptions>;
  legalOf: () => Promise<LegalLinks>;
  onOidcStart: (orgId: string) => Promise<void>;
  onCarryOver: (orgId: string) => Promise<void>;
  onStartAnew: (orgId: string) => Promise<void>;
} {
  return {
    optionsOf: (orgId) =>
      account?.loginOptions(orgId) ?? Promise.resolve({ registrationOpen: true }),
    legalOf: () => account?.legalLinks() ?? Promise.resolve({}),
    onOidcStart: toProvider,
    onCarryOver: async (orgId) => {
      if (!account) throw new Error('no backend to sign in to');
      location.assign(safeOidcAuthorizationUrl(await account.startOidcCarryOver(orgId)));
    },
    onStartAnew: async (orgId) => {
      if (!account) throw new Error('no backend to sign in to');
      await account.finishHeldSignIn(orgId);
      // The session came with the answer: the app loads again, signed in.
      location.assign(home);
    },
  };
}
