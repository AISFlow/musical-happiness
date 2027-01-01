/**
 * The link of an invitation as the server knows it: what it shows, and whether it still lets
 * anybody in. A link that does not is said to be so in one way, whatever is wrong with it, and
 * its token is forgotten (`fragment-token.ts`).
 */
import { forgetInviteToken } from '$lib/fragment-token.ts';
import { isBackendError, type InvitationPreview } from '$lib/state/backend.ts';

/** What reading a link gave: `found` is undefined for one that lets nobody in, or not read (`failed`). */
export interface LinkRead {
  found: InvitationPreview | undefined;
  failed: boolean;
}

/** Whether `error` says that the link lets nobody in. */
export const isUnavailable = (error: unknown): boolean =>
  isBackendError(error) && error.reason === 'invitation_unavailable';

/** The page's: the token in the address, and what asks the server about one. */
interface Context {
  token: string;
  preview: (token: string) => Promise<InvitationPreview>;
}

export class InvitationLink {
  readonly #context: () => Context;
  /** Token whose preview was refused as one that lets nobody in. */
  #refused = $state<string | undefined>(undefined);
  /** Token that stopped letting anybody in while the page was open. */
  #gone = $state<string | undefined>(undefined);

  constructor(context: () => Context) {
    this.#context = context;
  }

  get #token(): string {
    return this.#context().token;
  }

  /** What the link shows, read anew for another token. */
  readonly shown: Promise<LinkRead> = $derived.by(() => {
    const { token: requested, preview } = this.#context();
    if (requested === '') return Promise.resolve({ found: undefined, failed: false });
    return preview(requested).then(
      (found) => {
        if (requested === this.#token && this.#refused === requested) this.#refused = undefined;
        return { found, failed: false };
      },
      (error: unknown) => {
        const unavailable = isUnavailable(error);
        if (requested === this.#token) {
          this.#refused = unavailable ? requested : undefined;
          if (unavailable) forgetInviteToken();
        }
        // Anything but "no such link" may pass: the page offers to try again.
        return { found: undefined, failed: !unavailable };
      },
    );
  });

  /** The link let somebody in when it was read, and does no more. */
  get gone(): boolean {
    return this.#token !== '' && this.#gone === this.#token;
  }

  /** The link lets nobody in, as far as is known. */
  get unavailable(): boolean {
    return this.gone || this.#token === '' || this.#refused === this.#token;
  }

  /** `token`, which was accepted with, was refused as one that lets nobody in any more. */
  closed(token: string): void {
    if (token !== this.#token) return;
    forgetInviteToken();
    this.#gone = token;
  }
}
