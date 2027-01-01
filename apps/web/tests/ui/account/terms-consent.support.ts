/** The sign-in page making an account, as the tests of the terms fill it in. */
import { fireEvent, render, screen } from '@testing-library/svelte';
import { vi } from 'vitest';

import SignInPage from '$lib/features/account/SignInPage.svelte';
import { type ConsentPolicy } from '$lib/features/account/terms-agreement.svelte.ts';
import { type LegalLinks, type PolicyReading } from '$lib/logic/legal-links.ts';
import { type Registration } from '$lib/state/backend.ts';

export const BOTH: LegalLinks = { terms: 'https://fvoci.example/terms', privacy: '/privacy' };
export const AGREE =
  'I am 14 or older, and I agree to the Terms of Service and the Privacy Policy.';
export const REQUIRED =
  'To create an account, confirm that you are 14 or older and that you agree.';

/** The account the forms are filled in with (`fillAccount`), as they send it. */
export const ACCOUNT = {
  displayName: '',
  email: 'grace@example.test',
  password: 'a long password',
};

export async function fill(label: RegExp, value: string): Promise<void> {
  await fireEvent.input(screen.getByLabelText(label), { target: { value } });
}

/** Fills the form on the page in with `ACCOUNT`, its password twice. */
export async function fillAccount(): Promise<void> {
  await fill(/email/i, ACCOUNT.email);
  await fill(/^password$/i, ACCOUNT.password);
  await fill(/^confirm password$/i, ACCOUNT.password);
}

/** The sign-in page, its registration form shown and filled in. */
export async function registering(legalOf?: (reading?: PolicyReading) => Promise<ConsentPolicy>) {
  const onRegister = vi.fn((_registration: Registration) => Promise.resolve('made' as const));
  const onSignIn = vi.fn(() => Promise.resolve());
  render(SignInPage, {
    props: {
      onSignIn,
      onRegister,
      optionsOf: () => Promise.resolve({ registrationOpen: true }),
      ...(legalOf ? { legalOf } : {}),
    },
  });
  await fireEvent.click(await screen.findByRole('button', { name: 'New here? Create an account' }));
  await fillAccount();
  return { onRegister, onSignIn };
}
