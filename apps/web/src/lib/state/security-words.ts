/**
 * Which refusals ask the session to step up, and what a refusal of a step-up or of
 * a passkey's ceremony says, as the reader's language has it: for the step-up
 * dialog, the passkeys of the settings, the sign-in page and the organization
 * screen alike.
 */
import { m } from '$lib/i18n/paraglide/messages.js';

import { refusalOf } from '../logic/webauthn.ts';

import { isBackendError } from './problems.ts';

/**
 * What a refusal asks of the session before it goes on: any step-up (403
 * `step_up_required`), a passkey's (`passkey_step_up_required`), or nothing.
 */
export function stepUpAsked(error: unknown): 'any' | 'passkey' | undefined {
  if (!isBackendError(error) || error.status !== 403) return undefined;
  if (error.reason === 'step_up_required') return 'any';
  if (error.reason === 'passkey_step_up_required') return 'passkey';
  return undefined;
}

const BY_REASON: Readonly<Record<string, () => string>> = {
  invalid_credentials: m.step_up_wrong_password,
  passkey_refused: m.account_passkey_refused,
  passkeys_unavailable: m.passkeys_unavailable,
  last_sign_in: m.passkey_last_sign_in,
  passkey_step_up_required: m.step_up_passkey_only,
  too_many_requests: m.security_too_many,
};

/** What a refusal of a step-up, a passkey's ceremony or a change of passkeys says. */
export function securityProblem(error: unknown): string {
  const refused = refusalOf(error);
  if (refused === 'declined') return m.account_passkey_declined();
  if (refused === 'present') return m.passkey_present();
  if (!isBackendError(error)) return m.security_failed();
  const said = error.reason === undefined ? undefined : BY_REASON[error.reason];
  if (said) return said();
  return error.status === 429 ? m.security_too_many() : m.security_failed();
}
