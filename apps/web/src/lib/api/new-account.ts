/** What an account is made with, as `register` and `acceptInvitation` send it. */
import type { NewAccount } from '../state/account-types.ts';

import type { Schemas } from './convert.ts';

/**
 * The account as the server takes it: a handle or a display name that is empty is left
 * out, the handle for the server to make of the address, and so is what the form does
 * not say of the policies.
 */
export function accountOf(account: NewAccount): Schemas['NewAccount'] {
  const {
    acceptedTerms,
    acceptedPrivacy,
    confirmedAge,
    acceptedTermsVersion,
    acceptedPrivacyVersion,
  } = account;
  return {
    ...(account.username?.trim() ? { username: account.username } : {}),
    email: account.email,
    password: account.password,
    ...(account.displayName ? { displayName: account.displayName } : {}),
    ...(acceptedTerms !== undefined ? { acceptedTerms } : {}),
    ...(acceptedPrivacy !== undefined ? { acceptedPrivacy } : {}),
    ...(confirmedAge !== undefined ? { confirmedAge } : {}),
    ...(acceptedTermsVersion !== undefined ? { acceptedTermsVersion } : {}),
    ...(acceptedPrivacyVersion !== undefined ? { acceptedPrivacyVersion } : {}),
  };
}
