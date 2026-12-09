/**
 * The reader's passkeys, the step-up of the session (a password or a passkey shown
 * again, for the next 15 minutes), and an organization's deletion and passkey policy:
 * what the account settings, the sign-in page, the organization screen and the
 * operator console ask of the server through `Account.security`, fetched as their own
 * chunk the first time.
 */

/** A passkey of the reader's account. */
export interface Passkey {
  id: string;
  label: string;
  createdAt: number;
  /** When it last signed in or stepped up; never, while undefined. */
  lastUsedAt?: number;
  /** How the browser said it reaches the authenticator: hints for the next ceremony. */
  transports: string[];
  /** Whether it is kept beyond the one device (synced). */
  backedUp: boolean;
}

/** With what a session stepped up. */
export type StepUpMethod = 'password' | 'passkey';

/** What the session may step up with, and when it last did. */
export interface StepUpState {
  /** The account has a password to show again. */
  password: boolean;
  /** The account has a passkey, on a server that takes them. */
  passkey: boolean;
  /** When the session last stepped up, if it did within the window. */
  steppedUpAt?: number;
  method?: StepUpMethod;
  windowMillis: number;
}

/** Why an organization cannot be asked to be deleted. */
export type OrgDeletionRefusal = 'server_organization' | 'own_space';

/** What deleting an organization comes to, for its administrator. */
export interface OrgDeletion {
  orgId: string;
  /** Its name, which the asking types out. */
  name: string;
  graceDays: number;
  /** Its administrators step up with a passkey alone for this. */
  requirePasskey: boolean;
  refusal?: OrgDeletionRefusal;
  /** The asking that waits, undefined while the organization is in use; who asked, if still there. */
  scheduled?: { requestedAt: number; purgeAfter: number; requestedBy?: string };
}

/** Whether an organization requires passkeys of its administrators. */
export interface OrgPasskeyPolicy {
  required: boolean;
  /** Its plan lets it require them. */
  canRequire: boolean;
}

export interface Security {
  /** The reader's passkeys, the oldest first. */
  passkeys(): Promise<Passkey[]>;
  /**
   * Makes a passkey named `label` on this device, through the browser's own
   * prompt. 403 `step_up_required` for a session that did not step up; the
   * browser's refusal (`NotAllowedError`) when the reader turns it down.
   */
  addPasskey(label: string): Promise<Passkey>;
  renamePasskey(passkeyId: string, label: string): Promise<void>;
  /**
   * Takes one away, with the sessions it signed in. 409 `last_sign_in` for the
   * account's last way in; 403 `step_up_required` as above.
   */
  removePasskey(passkeyId: string): Promise<void>;
  stepUpState(): Promise<StepUpState>;
  /** Steps the session up with a passkey, through the browser's prompt. */
  stepUpWithPasskey(): Promise<void>;
  /**
   * Signs in with a passkey of this device, naming no account: 400
   * `passkey_refused` for one the server does not take.
   */
  signInWithPasskey(): Promise<void>;
  orgDeletion(orgId: string): Promise<OrgDeletion>;
  /**
   * Asks for the organization to be deleted, `name` its name typed out: 403
   * `step_up_required` or `passkey_step_up_required`, 400 for another name.
   */
  scheduleOrgDeletion(orgId: string, name: string): Promise<OrgDeletion>;
  /** Takes the asking back; 403 as for asking. */
  cancelOrgDeletion(orgId: string): Promise<void>;
  orgPasskeyPolicy(orgId: string): Promise<OrgPasskeyPolicy>;
  /** 403 `passkey_step_up_required` for a session that did not step up with a passkey. */
  setOrgPasskeyPolicy(orgId: string, required: boolean): Promise<OrgPasskeyPolicy>;
}
