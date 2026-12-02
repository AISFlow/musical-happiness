import { describe, expect, it } from 'vitest';

import {
  MAXIMUM_PASSWORD_BYTES,
  checkNewPassword,
  evaluatePassword,
} from '$lib/logic/password-policy.ts';

describe('evaluatePassword and checkNewPassword (Korean PIPA rules)', () => {
  it('accepts 3-class 8+ character passwords, 2-class 10+ character passwords, and Korean passphrases', () => {
    for (const valid of [
      'Pa$$word1',
      'Abcdef1!',
      'test-password',
      'abcdefgh12',
      '123456789!',
      'Aaa1!bcd',
      '비밀번호여덟a1',
      '한글과 공백 긴 문장 1',
      '우리 팀 비밀번호 safety',
    ]) {
      const result = evaluatePassword(valid, { username: 'alice', email: 'alice@example.com' });
      expect(result.ok, valid).toBe(true);
      expect(checkNewPassword(valid, { username: 'alice', email: 'alice@example.com' })).toBe(
        undefined,
      );
    }
  });

  it('refuses empty, control-character, too-short, and too-long passwords in server order', () => {
    expect(checkNewPassword('')).toBe('required');
    expect(evaluatePassword('').ok).toBe(false);

    for (const control of [
      '\0',
      'abc\0def1!',
      'Pa$$word1\n',
      'Pa$$word1\r',
      'Pa$$\tword1',
      'Pa$$1\u007fab',
      'Pa$$1\u0085ab',
    ]) {
      expect(checkNewPassword(control), JSON.stringify(control)).toBe('invalid_characters');
      expect(evaluatePassword(control).noControlChars).toBe(false);
    }

    // Surrogate pairs count as single Unicode scalar values: 7 emoji = 14 UTF-16 units, 7 chars.
    expect(evaluatePassword('😀😀😀😀😀😀😀').charCount).toBe(7);
    expect(checkNewPassword('😀😀😀😀😀😀😀')).toBe('too_short');
    expect(checkNewPassword('Ab1!cde')).toBe('too_short');

    const atLimit = `${'a1!'.repeat(341)}a`;
    expect(new TextEncoder().encode(atLimit).length).toBe(MAXIMUM_PASSWORD_BYTES);
    expect(checkNewPassword(atLimit)).toBe(undefined);

    const overLimit = `${'a1!'.repeat(341)}ab`;
    expect(checkNewPassword(overLimit)).toBe('too_long');
  });

  it('refuses insufficient character classes (2 classes < 10 chars, 1 class >= 12 chars)', () => {
    for (const weak of [
      'Pa$$word',
      'Pa$$word!',
      'abcdefg12',
      '12345678!',
      'abcdefghijkl',
      '123456789012',
      '!@#$%^&*()-=',
      '한글로만된긴문장입니다여기에',
    ]) {
      expect(evaluatePassword(weak).hasLengthAndClasses, weak).toBe(false);
      expect(checkNewPassword(weak), weak).toBe('invalid_format');
    }
  });

  it('refuses 4 or more consecutive identical characters (ASCII case-insensitive)', () => {
    for (const repeated of ['aaaa1!bc', 'AaAa1!bc', 'Abc1111!', 'Abc1!!!!', '가가가가abc1!']) {
      expect(evaluatePassword(repeated).hasNoFourRepeats, repeated).toBe(false);
      expect(checkNewPassword(repeated), repeated).toBe('invalid_format');
    }
    expect(evaluatePassword('Aaa1!bcd').hasNoFourRepeats).toBe(true);
  });

  it('refuses passwords matching username, email, or email local-part (3+ chars)', () => {
    expect(
      checkNewPassword('  alice_123!  ', {
        username: 'Alice_123!',
        email: 'other@example.com',
      }),
    ).toBe('invalid_format');
    expect(
      checkNewPassword('alice.1@example.com', {
        username: 'other',
        email: 'Alice.1@Example.COM',
      }),
    ).toBe('invalid_format');
    expect(
      checkNewPassword('  local_part1  ', {
        username: 'other',
        email: 'Local_Part1@example.com',
      }),
    ).toBe('invalid_format');
    expect(
      checkNewPassword('   a1b  ', {
        username: 'other',
        email: 'A1B@example.com',
      }),
    ).toBe('invalid_format');

    // Local part shorter than 3 characters does not trigger local-part rejection.
    expect(
      checkNewPassword('   a1   ', {
        username: 'other',
        email: 'a1@example.com',
      }),
    ).toBe(undefined);
  });
});
