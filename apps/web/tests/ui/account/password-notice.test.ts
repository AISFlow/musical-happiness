/**
 * The notice that asks an account without a password to set one: why, set
 * from the notice itself, a session too old led through the provider again,
 * a refused password told at its field, and closed for good.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import PasswordNotice from '$lib/features/account/PasswordNotice.svelte';
import { BackendError } from '$lib/state/index.ts';

afterEach(cleanup);

function mount(onSet: (password: string) => Promise<void>) {
  const props = {
    username: 'grace',
    email: 'grace@example.test',
    onSet: vi.fn(onSet),
    onSignInAgain: vi.fn(() => Promise.resolve()),
    onDismiss: vi.fn(),
    onClose: vi.fn(),
  };
  render(PasswordNotice, { props });
  return props;
}

async function setPassword(password: string, confirmPassword = password): Promise<void> {
  await fireEvent.input(screen.getByLabelText('New password'), { target: { value: password } });
  await fireEvent.input(screen.getByLabelText('Confirm password'), {
    target: { value: confirmPassword },
  });
  await fireEvent.click(screen.getByRole('button', { name: 'Set password' }));
}

describe('the notice to set a password', () => {
  it('says why, sets it, and then says how to sign in', async () => {
    const props = mount(() => Promise.resolve());
    const notice = screen.getByRole('region', { name: 'Set a password' });
    expect(notice).toHaveTextContent('nothing else opens My space');
    expect(notice).toHaveTextContent('My space asks for it once after each single sign-on');
    // It takes no focus of its own.
    expect(notice).not.toContainElement(document.activeElement as HTMLElement | null);
    await setPassword('a long password');
    expect(props.onSet).toHaveBeenCalledExactlyOnceWith('a long password');
    const done = await screen.findByTestId('password-notice-done');
    expect(done).toHaveTextContent('Your user name is grace');
    const close = screen.getByRole('button', { name: 'Close' });
    await waitFor(() => {
      expect(close).toHaveFocus();
    });
    await fireEvent.click(close);
    expect(props.onClose).toHaveBeenCalledOnce();
    expect(props.onDismiss).not.toHaveBeenCalled();
  });

  it('leads a session too old to vouch through the provider again', async () => {
    const props = mount(() =>
      Promise.reject(new BackendError(403, { reason: 'sign_in_again', detail: 'again' })),
    );
    expect(screen.queryByTestId('password-notice-provider')).toBeNull();
    await setPassword('a long password');
    expect(await screen.findByTestId('password-notice-problem')).toHaveTextContent(
      'Sign in through single sign-on again, then set it within five minutes.',
    );
    await fireEvent.click(screen.getByTestId('password-notice-provider'));
    expect(props.onSignInAgain).toHaveBeenCalledOnce();
  });

  it('tells a refused password at its field', async () => {
    mount(() =>
      Promise.reject(
        new BackendError(400, {
          errors: [{ pointer: '/password', reason: 'too_short', detail: 'short' }],
        }),
      ),
    );
    await setPassword('short');
    const field = screen.getByLabelText('New password');
    await waitFor(() => {
      expect(field).toHaveFocus();
    });
    expect(field).toHaveAttribute('aria-invalid', 'true');
    expect(screen.getByTestId('password-notice-problem')).toHaveTextContent(
      'The new password needs at least 8 characters.',
    );
  });

  it('says so of an account that has a password already, and has nothing left to ask', async () => {
    mount(() => Promise.reject(new BackendError(409, { detail: 'has one' })));
    await setPassword('a long password');
    expect(await screen.findByTestId('password-notice-done')).toHaveTextContent(
      'This account has a password already.',
    );
    expect(screen.queryByLabelText('New password')).toBeNull();
    // The form gave way: the focus is on what is left to do.
    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus();
    });
  });

  it('closes for good with its own button', async () => {
    const props = mount(() => Promise.resolve());
    await fireEvent.click(screen.getByRole('button', { name: "Don't show again" }));
    expect(props.onDismiss).toHaveBeenCalledOnce();
    expect(props.onSet).not.toHaveBeenCalled();
  });

  it('blocks mismatched confirmation, checks email/username PIPA rules, and toggles password visibility', async () => {
    const props = mount(() => Promise.resolve());
    const primary = screen.getByTestId('password-notice-field');
    const confirm = screen.getByLabelText('Confirm password');
    const toggles = screen.getAllByRole('button', { name: 'Show password' });
    expect(toggles).toHaveLength(2);
    const primaryToggle = toggles[0];
    if (!primaryToggle) throw new Error('missing primary toggle');

    expect(primaryToggle).toHaveAttribute('aria-pressed', 'false');
    expect(primaryToggle).toHaveAttribute('title', 'Show password');
    await fireEvent.click(primaryToggle);
    expect(primary).toHaveAttribute('type', 'text');
    expect(primaryToggle).toHaveAttribute('aria-label', 'Show password');
    expect(primaryToggle).toHaveAttribute('aria-pressed', 'true');
    expect(primaryToggle).toHaveAttribute('title', 'Hide password');

    // Matching the account's email keeps the distinct rule unmet, with sr-only status text.
    expect(screen.getByTestId('password-rule-classes')).toHaveTextContent('Not met:');
    expect(screen.getByTestId('password-rule-distinct')).toHaveTextContent('Not met:');
    await fireEvent.input(primary, { target: { value: 'grace@example.test' } });
    expect(screen.getByTestId('password-rule-classes')).toHaveTextContent('✓');
    expect(screen.getByTestId('password-rule-classes')).toHaveTextContent('Met:');
    expect(screen.getByTestId('password-rule-distinct')).toHaveTextContent('•');
    expect(screen.getByTestId('password-rule-distinct')).toHaveTextContent('Not met:');

    await fireEvent.input(primary, { target: { value: 'Pa$$word1' } });
    expect(screen.getByTestId('password-rule-classes')).toHaveTextContent('✓');
    expect(screen.getByTestId('password-rule-classes')).toHaveTextContent('Met:');
    expect(screen.getByTestId('password-rule-distinct')).toHaveTextContent('✓');
    expect(screen.getByTestId('password-rule-distinct')).toHaveTextContent('Met:');

    // Typing a valid prefix does not trigger premature mismatch or aria-invalid.
    await fireEvent.input(confirm, { target: { value: 'Pa$$' } });
    expect(screen.queryByTestId('problem-password-confirm')).toBeNull();
    expect(confirm).not.toHaveAttribute('aria-invalid');

    // Blurring an incomplete confirmation surfaces polite mismatch feedback without role="alert".
    await fireEvent.blur(confirm);
    const politeMismatch = screen.getByTestId('problem-password-confirm');
    expect(politeMismatch).toHaveTextContent('Passwords do not match.');
    expect(politeMismatch).not.toHaveAttribute('role');
    expect(politeMismatch).toHaveAttribute('aria-live', 'polite');

    // Submitting mismatched confirmation blocks onSet, announces role="alert", and focuses confirm.
    await fireEvent.click(screen.getByRole('button', { name: 'Set password' }));
    const submitMismatch = await screen.findByTestId('problem-password-confirm');
    expect(submitMismatch).toHaveAttribute('role', 'alert');
    await waitFor(() => {
      expect(confirm).toHaveFocus();
    });
    expect(props.onSet).not.toHaveBeenCalled();

    await fireEvent.input(confirm, { target: { value: 'Pa$$word1' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Set password' }));
    await waitFor(() => {
      expect(props.onSet).toHaveBeenCalledExactlyOnceWith('Pa$$word1');
    });
  });
});
