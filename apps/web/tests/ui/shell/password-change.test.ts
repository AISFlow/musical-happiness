/**
 * What the form that changes the password says about each refusal, and at
 * which field.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import NewPasswordFields from '$lib/components/password/NewPasswordFields.svelte';
import PasswordChange from '$lib/features/shell/PasswordChange.svelte';
import { passwordProblemOf } from '$lib/features/shell/password-change.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { refusedMember, BackendError } from '$lib/state/backend.ts';

afterEach(() => {
  cleanup();
  void setLocale('en', { reload: false });
});

const refusal = (status: 400 | 409 | 429 | 500, extra: object = {}) =>
  new BackendError(status, { detail: 'no', ...extra });

describe('a refused change of the password', () => {
  it('points at the current password when it is wrong', () => {
    expect(
      passwordProblemOf(
        refusal(400, {
          reason: 'invalid_credentials',
          errors: [refusedMember('oldPassword', 'invalid_credentials')],
        }),
        'long enough',
      ),
    ).toEqual({ text: 'The current password is wrong.', field: 'current' });
  });

  it('tells a new password that is too short from one that is too long, by the server’s measures', () => {
    // Told by the member `errors` points at, with the server's reason.
    const tooShort = refusal(400, { errors: [refusedMember('newPassword', 'too_short')] });
    expect(passwordProblemOf(tooShort, 'short')).toEqual({
      text: 'The new password needs at least 8 characters.',
      field: 'next',
    });
    // A reason this page does not know: its measures decide. Seven characters,
    // though fourteen UTF-16 units, are too short, as the server counts.
    const measured = refusal(400, { errors: [refusedMember('newPassword')] });
    expect(passwordProblemOf(measured, '😀😀😀😀😀😀😀').text).toBe(
      'The new password needs at least 8 characters.',
    );
    expect(passwordProblemOf(measured, '가'.repeat(342))).toEqual({
      text: 'The new password is too long.',
      field: 'next',
    });
    const tooLong = refusal(400, { errors: [refusedMember('newPassword', 'too_long')] });
    expect(passwordProblemOf(tooLong, 'long enough').text).toBe('The new password is too long.');
    // The reason decides, whatever this page measured.
    expect(passwordProblemOf(tooShort, 'long enough').text).toBe(
      'The new password needs at least 8 characters.',
    );

    const invalidFormat = refusal(400, {
      errors: [refusedMember('newPassword', 'invalid_format')],
    });
    const formatProblem = passwordProblemOf(invalidFormat, 'abcdefghij');
    expect(formatProblem.field).toBe('next');
    expect(formatProblem.text).toContain('3 character types');

    const invalidChars = refusal(400, {
      errors: [refusedMember('newPassword', 'invalid_characters')],
    });
    expect(passwordProblemOf(invalidChars, 'Pa$$word1\n')).toEqual({
      text: 'Passwords cannot contain control characters.',
      field: 'next',
    });
  });

  it('says what to do after a change elsewhere, too many tries, or anything else', () => {
    expect(passwordProblemOf(refusal(409), 'long enough').text).toBe(
      'The password was changed somewhere else meanwhile. Sign in again with the new one.',
    );
    expect(passwordProblemOf(refusal(429), 'long enough').text).toBe(
      'Too many tries. Wait a moment and try again.',
    );
    expect(passwordProblemOf(refusal(500), 'long enough')).toEqual({
      text: 'That did not work. Try again.',
      field: undefined,
    });
    expect(passwordProblemOf(new Error('bug'), 'long enough').field).toBeUndefined();
  });

  it('requires matching confirmation, toggles password visibility, and checks identity in PasswordChange', async () => {
    void setLocale('ko', { reload: false });
    const onChange = vi.fn(() => Promise.resolve());
    render(PasswordChange, {
      props: { onChange, username: 'keyholder', email: 'keyholder@example.test' },
    });
    await fireEvent.click(screen.getByRole('button', { name: '비밀번호 바꾸기' }));

    const current = screen.getByLabelText('지금 비밀번호');
    const next = screen.getByLabelText('새 비밀번호');
    const confirm = screen.getByLabelText('비밀번호 확인');
    const toggles = screen.getAllByRole('button', { name: '비밀번호 보기' });
    expect(toggles).toHaveLength(3);
    const nextToggle = toggles[1];
    if (!nextToggle) throw new Error('missing next password toggle');
    await fireEvent.click(nextToggle);
    expect(next).toHaveAttribute('type', 'text');
    expect(nextToggle).toHaveAttribute('aria-label', '비밀번호 보기');
    expect(nextToggle).toHaveAttribute('aria-pressed', 'true');
    expect(nextToggle).not.toHaveAttribute('title');
    await fireEvent.pointerEnter(nextToggle);
    await waitFor(() => {
      expect(document.querySelector('[data-slot="tooltip-content"]')).toHaveTextContent(
        '비밀번호 숨기기',
      );
    });
    await fireEvent.pointerLeave(nextToggle);

    // Matching email marks the distinct checklist item unmet.
    await fireEvent.input(next, { target: { value: 'keyholder@example.test' } });
    expect(screen.getByTestId('password-rule-classes')).toHaveTextContent('✓');
    expect(screen.getByTestId('password-rule-distinct')).toHaveTextContent('•');

    // Valid PIPA password with mismatched confirmation blocks submit and focuses confirm.
    await fireEvent.input(current, { target: { value: 'Old-pass-1!' } });
    await fireEvent.input(next, { target: { value: 'New-pass-2!' } });
    await fireEvent.input(confirm, { target: { value: 'New-pass-9!' } });
    await fireEvent.click(screen.getByRole('button', { name: '비밀번호 바꾸기' }));
    expect(await screen.findByTestId('problem-password-confirm')).toHaveTextContent(
      '비밀번호가 일치하지 않습니다.',
    );
    await waitFor(() => {
      expect(confirm).toHaveFocus();
    });
    expect(onChange).not.toHaveBeenCalled();

    await fireEvent.input(confirm, { target: { value: 'New-pass-2!' } });
    await fireEvent.click(screen.getByRole('button', { name: '비밀번호 바꾸기' }));
    await waitFor(() => {
      expect(onChange).toHaveBeenCalledExactlyOnceWith('Old-pass-1!', 'New-pass-2!');
    });
  });

  it('gives the focus back to where it was after a refusal that is about no field', async () => {
    void setLocale('en', { reload: false });
    let refuse: (error: unknown) => void = () => undefined;
    const onChange = vi.fn(
      () =>
        new Promise<void>((_, reject) => {
          refuse = reject;
        }),
    );
    render(PasswordChange, { props: { onChange } });
    await fireEvent.click(screen.getByRole('button', { name: 'Change password' }));
    await fireEvent.input(screen.getByLabelText('Current password'), {
      target: { value: 'Old-pass-1!' },
    });
    await fireEvent.input(screen.getByLabelText('New password'), {
      target: { value: 'New-pass-2!' },
    });
    const confirm = screen.getByLabelText('Confirm password');
    await fireEvent.input(confirm, { target: { value: 'New-pass-2!' } });
    confirm.focus();
    const form = confirm.closest('form');
    if (!form) throw new Error('no form');
    await fireEvent.submit(form);
    await waitFor(() => {
      expect(onChange).toHaveBeenCalledOnce();
    });
    // A browser takes the focus from a control that is turned off; jsdom keeps it there.
    expect(confirm).toBeDisabled();
    confirm.blur();
    refuse(refusal(429));
    await waitFor(() => {
      expect(screen.getByRole('alert')).toHaveTextContent('Too many tries.');
    });
    await waitFor(() => {
      expect(confirm).toHaveFocus();
    });
  });

  it('resets revealed visibility, confirmation input, and mismatch state when resetConfirm() runs while mounted', async () => {
    void setLocale('en', { reload: false });
    const { component } = render(NewPasswordFields, {
      props: {
        id: 'mounted-pw',
        label: 'New password',
        value: 'Pa$$word1',
      },
    });

    const primary = screen.getByLabelText('New password');
    const confirm = screen.getByLabelText('Confirm password');
    const toggles = screen.getAllByRole('button', { name: 'Show password' });
    expect(toggles).toHaveLength(2);
    const [primaryToggle, confirmToggle] = toggles;
    if (!primaryToggle || !confirmToggle) throw new Error('missing password toggles');

    await fireEvent.click(primaryToggle);
    await fireEvent.click(confirmToggle);
    expect(primary).toHaveAttribute('type', 'text');
    expect(confirm).toHaveAttribute('type', 'text');
    expect(primaryToggle).toHaveAttribute('aria-pressed', 'true');
    expect(confirmToggle).toHaveAttribute('aria-pressed', 'true');

    await fireEvent.input(confirm, { target: { value: 'Wrong-pass-1' } });
    expect(screen.getByTestId('problem-password-confirm')).toHaveAttribute('aria-live', 'polite');

    (component as { resetConfirm: () => void }).resetConfirm();
    await waitFor(() => {
      expect(primary).toHaveAttribute('type', 'password');
      expect(confirm).toHaveAttribute('type', 'password');
    });
    expect(primaryToggle).toHaveAttribute('aria-pressed', 'false');
    expect(confirmToggle).toHaveAttribute('aria-pressed', 'false');
    expect(confirm).toHaveValue('');
    expect(screen.queryByTestId('problem-password-confirm')).toBeNull();
  });

  it('warns before submit when WebDAV device tokens are active, and hides the warning when none are', async () => {
    void setLocale('ko', { reload: false });
    const readDavTokenCount = vi.fn<() => Promise<number>>().mockResolvedValueOnce(2);
    render(PasswordChange, {
      props: {
        onChange: vi.fn(() => Promise.resolve()),
        readDavTokenCount,
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: '비밀번호 바꾸기' }));
    await waitFor(() => {
      expect(screen.getByTestId('password-dav-revoke-warning')).toHaveTextContent(
        'WebDAV로 연결된 기기 2개의 연결도 끊깁니다. 새 토큰을 발급해 다시 연결해야 합니다.',
      );
    });

    cleanup();
    void setLocale('en', { reload: false });
    const zeroCount = vi.fn<() => Promise<number>>().mockResolvedValueOnce(0);
    render(PasswordChange, {
      props: {
        onChange: vi.fn(() => Promise.resolve()),
        readDavTokenCount: zeroCount,
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: 'Change password' }));
    await waitFor(() => {
      expect(zeroCount).toHaveBeenCalledOnce();
      expect(screen.queryByTestId('password-dav-revoke-warning')).toBeNull();
    });
  });

  it('shows a generic WebDAV revocation warning while count is pending or after it fails', async () => {
    void setLocale('en', { reload: false });
    let resolvePending: ((count: number) => void) | undefined;
    const pendingCount = vi.fn(
      () =>
        new Promise<number>((resolve) => {
          resolvePending = resolve;
        }),
    );
    render(PasswordChange, {
      props: {
        onChange: vi.fn(() => Promise.resolve()),
        readDavTokenCount: pendingCount,
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: 'Change password' }));
    expect(screen.getByTestId('password-dav-revoke-warning')).toHaveTextContent(
      'Any WebDAV-connected devices will also be disconnected. Issue a new token to reconnect them.',
    );

    resolvePending?.(0);
    await waitFor(() => {
      expect(screen.queryByTestId('password-dav-revoke-warning')).toBeNull();
    });

    cleanup();
    const failedCount = vi.fn(() => Promise.reject(new Error('network')));
    render(PasswordChange, {
      props: {
        onChange: vi.fn(() => Promise.resolve()),
        readDavTokenCount: failedCount,
      },
    });

    await fireEvent.click(screen.getByRole('button', { name: 'Change password' }));
    await waitFor(() => {
      expect(failedCount).toHaveBeenCalledOnce();
    });
    expect(screen.getByTestId('password-dav-revoke-warning')).toHaveTextContent(
      'Any WebDAV-connected devices will also be disconnected. Issue a new token to reconnect them.',
    );
  });
});
