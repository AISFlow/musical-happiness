import { describe, expect, it } from 'vitest';

import {
  acceptMemoryInvitationPassword,
  changeMemoryPassword,
  registerMemoryPassword,
  resetMemoryPassword,
} from '$lib/state/memory/passwords.ts';
import { closeOwnSpace } from '$lib/state/memory/spaces.ts';

import { setup } from './support.ts';

describe('memory backend PIPA password rules', () => {
  it('enforces PIPA rules across registration, invitation, change, first-set, and reset', () => {
    const { world, backend } = setup();
    const reader = world.users.get(backend.userId);
    if (!reader) throw new Error('missing reader');

    expect(() => {
      registerMemoryPassword(world, 'new-u1', {
        username: 'alice_1!',
        email: 'alice_1!@example.test',
        password: 'alice_1!',
      });
    }).toThrow(expect.objectContaining({ status: 400 }));

    registerMemoryPassword(world, 'new-u1', {
      username: 'alice_1!',
      email: 'alice_1!@example.test',
      password: 'Pa$$word1',
    });
    expect(world.passwords.get('new-u1')).toBe('Pa$$word1');

    let inviteErr: unknown;
    try {
      acceptMemoryInvitationPassword(world, 'inv-u1', {
        username: 'guest',
        email: 'guest@example.test',
        password: 'aaaa1!bc',
      });
    } catch (error) {
      inviteErr = error;
    }
    expect(inviteErr).toMatchObject({
      status: 400,
      errors: [{ pointer: '/account/password', reason: 'invalid_format' }],
    });

    expect(() => {
      closeOwnSpace(world, reader.id, 'short');
    }).toThrow(expect.objectContaining({ status: 400 }));
    closeOwnSpace(world, reader.id, 'Old-pass-1!');

    let changeErr: unknown;
    try {
      changeMemoryPassword(world, reader.id, 'Old-pass-1!', reader.email);
    } catch (error) {
      changeErr = error;
    }
    expect(changeErr).toMatchObject({
      status: 400,
      errors: [{ pointer: '/newPassword', reason: 'invalid_format' }],
    });

    changeMemoryPassword(world, reader.id, 'Old-pass-1!', 'New-pass-2!');
    expect(world.passwords.get(reader.id)).toBe('New-pass-2!');

    expect(() => {
      resetMemoryPassword(world, reader.id, 'Pa$$word');
    }).toThrow(expect.objectContaining({ status: 400 }));
    resetMemoryPassword(world, reader.id, 'Reset-pass-3!');
    expect(world.passwords.get(reader.id)).toBe('Reset-pass-3!');
  });
});
