/**
 * Password creation, change, invitation acceptance, and recovery rules in the
 * in-memory backend, matching `crates/model::check_new_password_for` and
 * `crates/server::app::auth`.
 */
import {
  MAXIMUM_PASSWORD_BYTES,
  MINIMUM_PASSWORD_LENGTH,
  checkNewPassword,
  type PasswordIdentity,
  type PasswordRefusalReason,
} from '../../logic/password-policy.ts';
import { BackendError } from '../problems.ts';

import { fail } from './refuse.ts';
import type { World } from './world.ts';

function detailOf(reason: PasswordRefusalReason, field: string): string {
  switch (reason) {
    case 'required':
      return field === 'newPassword' ? 'new password is required' : 'password is required';
    case 'invalid_characters':
      return 'password must not contain control characters';
    case 'too_short':
      return `password must be at least ${MINIMUM_PASSWORD_LENGTH} characters`;
    case 'too_long':
      return `password must be at most ${MAXIMUM_PASSWORD_BYTES} bytes`;
    case 'invalid_format':
      return 'password does not meet character combination, repetition, or identity rules';
  }
}

/** Refuses `password` as the server does when it violates PIPA creation rules. */
export function checkMemoryNewPassword(
  password: string,
  options: PasswordIdentity & { field?: string; within?: string } = {},
): void {
  const field = options.field ?? 'password';
  const reason = checkNewPassword(password, options);
  if (reason !== undefined) {
    fail(400, detailOf(reason, field), {
      field,
      ...(options.within === undefined ? {} : { within: options.within }),
      reason,
    });
  }
}

/** Validates and records a newly registered user's password in memory (`register`). */
export function registerMemoryPassword(
  world: World,
  userId: string,
  account: { username: string; email: string; password: string },
): void {
  checkMemoryNewPassword(account.password, {
    username: account.username,
    email: account.email,
    field: 'password',
  });
  world.passwords.set(userId, account.password);
}

/** Validates and records an invited newcomer's password in memory (`acceptInvitation`). */
export function acceptMemoryInvitationPassword(
  world: World,
  userId: string,
  account: { username: string; email: string; password: string },
): void {
  checkMemoryNewPassword(account.password, {
    username: account.username,
    email: account.email,
    field: 'password',
    within: 'account',
  });
  world.passwords.set(userId, account.password);
}

/** Changes a user's password in memory after checking both the new rules and old password. */
export function changeMemoryPassword(
  world: World,
  userId: string,
  oldPassword: string,
  newPassword: string,
): void {
  if (oldPassword.length === 0) {
    fail(400, 'old password is required', { field: 'oldPassword', reason: 'required' });
  }
  const user = world.users.get(userId) ?? fail(404, 'user not found');
  checkMemoryNewPassword(newPassword, {
    username: user.username,
    email: user.email,
    field: 'newPassword',
  });
  const kept = world.passwords.get(userId);
  if (kept === undefined || kept !== oldPassword) {
    const refusal = { detail: 'the old password is wrong', reason: 'invalid_credentials' };
    throw new BackendError(400, {
      ...refusal,
      errors: [{ ...refusal, pointer: '/oldPassword' }],
    });
  }
  world.passwords.set(userId, newPassword);
}

/** Resets a user's password in memory (`completePasswordReset` / operator reset). */
export function resetMemoryPassword(world: World, userId: string, newPassword: string): void {
  checkMemoryNewPassword(newPassword, { field: 'password' });
  const user = world.users.get(userId) ?? fail(404, 'user not found');
  checkMemoryNewPassword(newPassword, {
    username: user.username,
    email: user.email,
    field: 'password',
  });
  world.passwords.set(userId, newPassword);
}
