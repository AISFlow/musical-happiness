import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  assertionOf,
  creationOptionsOf,
  fromBase64Url,
  passkeysSupported,
  refusalOf,
  registrationOf,
  requestOptionsOf,
  toBase64Url,
  type CreationOptionsJson,
} from '$lib/logic/webauthn.ts';

const bytes = (...values: number[]): ArrayBuffer => new Uint8Array(values).buffer;
const listed = (buffer: BufferSource | undefined): number[] =>
  buffer instanceof ArrayBuffer ? [...new Uint8Array(buffer)] : [];

describe('base64url', () => {
  it('reads and writes unpadded base64url, the bytes the alphabet differs on too', () => {
    // 0xfb 0xff: "+/8" in base64, "-_8" in base64url.
    expect(toBase64Url(bytes(0xfb, 0xff))).toBe('-_8');
    expect(listed(fromBase64Url('-_8'))).toEqual([0xfb, 0xff]);
    for (const length of [0, 1, 2, 3, 4, 31, 32]) {
      const made = Uint8Array.from({ length }, (_, at) => (at * 37 + 11) % 256);
      const text = toBase64Url(made);
      expect(text).not.toMatch(/[=+/]/);
      expect(listed(fromBase64Url(text))).toEqual([...made]);
    }
  });

  it('writes the bytes a view shows, not the whole of its buffer', () => {
    const view = new Uint8Array([9, 1, 2, 9]).subarray(1, 3);
    expect(toBase64Url(view)).toBe(toBase64Url(bytes(1, 2)));
  });
});

describe('the options of a ceremony', () => {
  const creation: CreationOptionsJson = {
    challenge: toBase64Url(bytes(1, 2, 3)),
    rp: { id: 'localhost', name: 'fvoci' },
    user: { id: toBase64Url(bytes(7, 7)), name: 'ada@example.com', displayName: 'Ada' },
    pubKeyCredParams: [
      { alg: -7, type: 'public-key' },
      { alg: -257, type: 'public-key' },
    ],
    timeout: 60_000,
    excludeCredentials: [{ id: toBase64Url(bytes(5)), type: 'public-key', transports: ['usb'] }],
    authenticatorSelection: {
      residentKey: 'required',
      requireResidentKey: true,
      userVerification: 'required',
    },
    attestation: 'none',
  };

  it('makes the bytes of a creation bytes, and keeps the rest', () => {
    const options = creationOptionsOf(creation);
    expect(listed(options.challenge)).toEqual([1, 2, 3]);
    expect(listed(options.user.id)).toEqual([7, 7]);
    expect(options.user.name).toBe('ada@example.com');
    expect(options.rp).toEqual({ id: 'localhost', name: 'fvoci' });
    expect(options.pubKeyCredParams.map(({ alg }) => alg)).toEqual([-7, -257]);
    expect(listed(options.excludeCredentials?.[0]?.id)).toEqual([5]);
    expect(options.excludeCredentials?.[0]?.transports).toEqual(['usb']);
    expect(options.authenticatorSelection?.residentKey).toBe('required');
    expect(options.attestation).toBe('none');
  });

  it('makes the bytes of a request bytes, naming no passkey for a sign-in', () => {
    const options = requestOptionsOf({
      challenge: toBase64Url(bytes(4, 2)),
      rpId: 'localhost',
      timeout: 60_000,
      allowCredentials: [],
      userVerification: 'required',
    });
    expect(listed(options.challenge)).toEqual([4, 2]);
    expect(options.rpId).toBe('localhost');
    expect(options.allowCredentials).toEqual([]);
  });
});

describe('what the browser answers', () => {
  it('writes a made passkey as the server reads it, transports where the browser tells', () => {
    const response = {
      clientDataJSON: bytes(1),
      attestationObject: bytes(2, 3),
      getTransports: () => ['internal', 'hybrid'],
    };
    const made = { id: 'AQ', rawId: bytes(1), type: 'public-key', response };
    expect(registrationOf(made as unknown as PublicKeyCredential)).toEqual({
      id: 'AQ',
      rawId: 'AQ',
      type: 'public-key',
      response: {
        clientDataJSON: 'AQ',
        attestationObject: 'AgM',
        transports: ['internal', 'hybrid'],
      },
    });
    const older = { ...made, response: { clientDataJSON: bytes(1), attestationObject: bytes(2) } };
    expect(registrationOf(older as unknown as PublicKeyCredential).response.transports).toEqual([]);
  });

  it('writes a signature as the server reads it, with the user handle when there is one', () => {
    const signed = {
      id: 'AQ',
      rawId: bytes(1),
      type: 'public-key',
      response: {
        clientDataJSON: bytes(1),
        authenticatorData: bytes(2),
        signature: bytes(3),
        userHandle: bytes(4),
      },
    };
    expect(assertionOf(signed as unknown as PublicKeyCredential).response).toEqual({
      clientDataJSON: 'AQ',
      authenticatorData: 'Ag',
      signature: 'Aw',
      userHandle: 'BA',
    });
    const without = { ...signed, response: { ...signed.response, userHandle: null } };
    expect(assertionOf(without as unknown as PublicKeyCredential).response.userHandle).toBeNull();
  });

  it('tells a prompt turned down or timed out, and a passkey this device holds already', () => {
    expect(refusalOf(new DOMException('no', 'NotAllowedError'))).toBe('declined');
    expect(refusalOf(new DOMException('gone', 'AbortError'))).toBe('declined');
    expect(refusalOf(new DOMException('held', 'InvalidStateError'))).toBe('present');
    expect(refusalOf(new DOMException('other', 'SecurityError'))).toBeUndefined();
    expect(refusalOf(new Error('NotAllowedError'))).toBeUndefined();
  });
});

describe('passkeysSupported', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('is true only where the browser has passkeys and their credentials', () => {
    vi.stubGlobal('PublicKeyCredential', Object);
    vi.stubGlobal('navigator', { credentials: {} });
    expect(passkeysSupported()).toBe(true);
    vi.stubGlobal('navigator', {});
    expect(passkeysSupported()).toBe(false);
    vi.unstubAllGlobals();
    const held = Object.getOwnPropertyDescriptor(globalThis, 'PublicKeyCredential');
    Reflect.deleteProperty(globalThis, 'PublicKeyCredential');
    try {
      expect(passkeysSupported()).toBe(false);
    } finally {
      if (held) Object.defineProperty(globalThis, 'PublicKeyCredential', held);
    }
  });
});
