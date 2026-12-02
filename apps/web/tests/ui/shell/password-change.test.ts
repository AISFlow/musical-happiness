/**
 * What the form that changes the password says about each refusal, and at
 * which field.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import PasswordChange from '$lib/features/shell/PasswordChange.svelte';
import { passwordProblemOf } from '$lib/features/shell/password-change.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { refusedMember } from '$lib/state/backend.ts';
import { BackendError } from '$lib/state/index.ts';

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
          errors: [refusedMember('oldPassword', 'wrong', 'invalid_credentials')],
        }),
        'long enough',
      ),
    ).toEqual({ text: 'The current password is wrong.', field: 'current' });
  });

  it('tells a new password that is too short from one that is too long, by the server’s measures', () => {
    // Told by the member `errors` points at, with the server's reason.
    const tooShort = refusal(400, { errors: [refusedMember('newPassword', 'no', 'too_short')] });
    expect(passwordProblemOf(tooShort, 'short')).toEqual({
      text: 'The new password needs at least 8 characters.',
      field: 'next',
    });
    // A reason this page does not know: its measures decide. Seven characters,
    // though fourteen UTF-16 units, are too short, as the server counts.
    const measured = refusal(400, { errors: [refusedMember('newPassword', 'no')] });
    expect(passwordProblemOf(measured, '😀😀😀😀😀😀😀').text).toBe(
      'The new password needs at least 8 characters.',
    );
    expect(passwordProblemOf(measured, '가'.repeat(342))).toEqual({
      text: 'The new password is too long.',
      field: 'next',
    });
    const tooLong = refusal(400, { errors: [refusedMember('newPassword', 'no', 'too_long')] });
    expect(passwordProblemOf(tooLong, 'long enough').text).toBe('The new password is too long.');
    // The reason decides, whatever this page measured.
    expect(passwordProblemOf(tooShort, 'long enough').text).toBe(
      'The new password needs at least 8 characters.',
    );

    const invalidFormat = refusal(400, {
      errors: [refusedMember('newPassword', 'no', 'invalid_format')],
    });
    const formatProblem = passwordProblemOf(invalidFormat, 'abcdefghij');
    expect(formatProblem.field).toBe('next');
    expect(formatProblem.text).toContain('3 character types');

    const invalidChars = refusal(400, {
      errors: [refusedMember('newPassword', 'no', 'invalid_characters')],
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
    expect(screen.getByRole('button', { name: '비밀번호 숨기기' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );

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
});
