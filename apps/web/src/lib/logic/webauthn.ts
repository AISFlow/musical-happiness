/**
 * A passkey's ceremonies as data: the options the server writes (bytes as unpadded
 * base64url text) as the browser takes them (`navigator.credentials`), and what the
 * browser answers as the server reads it. The shapes are those of the contract
 * (`PasskeyCreationOptions`, `PasskeyRegistration`, …), written out here, below it.
 */

/** A credential the server names: to leave out of a new one, or to sign with. */
export interface DescriptorJson {
  id: string;
  type: string;
  transports: string[];
}

export interface CreationOptionsJson {
  challenge: string;
  rp: { id: string; name: string };
  user: { id: string; name: string; displayName: string };
  pubKeyCredParams: { alg: number; type: string }[];
  timeout: number;
  excludeCredentials: DescriptorJson[];
  authenticatorSelection: {
    residentKey: string;
    requireResidentKey: boolean;
    userVerification: string;
  };
  attestation: string;
}

export interface RequestOptionsJson {
  challenge: string;
  rpId: string;
  timeout: number;
  allowCredentials: DescriptorJson[];
  userVerification: string;
}

export interface RegistrationJson {
  id: string;
  rawId: string;
  type: string;
  response: { clientDataJSON: string; attestationObject: string; transports: string[] };
}

export interface AssertionJson {
  id: string;
  rawId: string;
  type: string;
  response: {
    clientDataJSON: string;
    authenticatorData: string;
    signature: string;
    userHandle: string | null;
  };
}

/** The bytes of unpadded base64url text. */
export function fromBase64Url(text: string): ArrayBuffer {
  const base64 = text.replaceAll('-', '+').replaceAll('_', '/');
  const binary = atob(base64.padEnd(base64.length + ((4 - (base64.length % 4)) % 4), '='));
  const bytes = new Uint8Array(binary.length);
  for (let at = 0; at < binary.length; at += 1) bytes[at] = binary.charCodeAt(at);
  return bytes.buffer;
}

/** Bytes as unpadded base64url text. */
export function toBase64Url(bytes: ArrayBuffer | ArrayBufferView): string {
  const view =
    bytes instanceof ArrayBuffer
      ? new Uint8Array(bytes)
      : new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let binary = '';
  for (const byte of view) binary += String.fromCharCode(byte);
  return btoa(binary).replaceAll('+', '-').replaceAll('/', '_').replace(/=+$/, '');
}

function descriptorOf(descriptor: DescriptorJson): PublicKeyCredentialDescriptor {
  return {
    id: fromBase64Url(descriptor.id),
    type: 'public-key',
    transports: descriptor.transports as AuthenticatorTransport[],
  };
}

/** The options of making a passkey, as `navigator.credentials.create` takes them. */
export function creationOptionsOf(json: CreationOptionsJson): PublicKeyCredentialCreationOptions {
  return {
    challenge: fromBase64Url(json.challenge),
    rp: json.rp,
    user: { ...json.user, id: fromBase64Url(json.user.id) },
    pubKeyCredParams: json.pubKeyCredParams.map(({ alg }) => ({ alg, type: 'public-key' })),
    timeout: json.timeout,
    excludeCredentials: json.excludeCredentials.map(descriptorOf),
    authenticatorSelection: {
      residentKey: json.authenticatorSelection.residentKey as ResidentKeyRequirement,
      requireResidentKey: json.authenticatorSelection.requireResidentKey,
      userVerification: json.authenticatorSelection.userVerification as UserVerificationRequirement,
    },
    attestation: json.attestation as AttestationConveyancePreference,
  };
}

/** The options of signing with a passkey, as `navigator.credentials.get` takes them. */
export function requestOptionsOf(json: RequestOptionsJson): PublicKeyCredentialRequestOptions {
  return {
    challenge: fromBase64Url(json.challenge),
    rpId: json.rpId,
    timeout: json.timeout,
    allowCredentials: json.allowCredentials.map(descriptorOf),
    userVerification: json.userVerification as UserVerificationRequirement,
  };
}

/** A passkey the browser made, as `registerPasskey` takes it. */
export function registrationOf(credential: PublicKeyCredential): RegistrationJson {
  const response = credential.response as AuthenticatorAttestationResponse;
  return {
    id: credential.id,
    rawId: toBase64Url(credential.rawId),
    type: credential.type,
    response: {
      clientDataJSON: toBase64Url(response.clientDataJSON),
      attestationObject: toBase64Url(response.attestationObject),
      // Older engines do not tell (`getTransports` is newer than the rest).
      transports: 'getTransports' in response ? response.getTransports() : [],
    },
  };
}

/** What a passkey signed, as the sign-in and the step-up take it. */
export function assertionOf(credential: PublicKeyCredential): AssertionJson {
  const response = credential.response as AuthenticatorAssertionResponse;
  return {
    id: credential.id,
    rawId: toBase64Url(credential.rawId),
    type: credential.type,
    response: {
      clientDataJSON: toBase64Url(response.clientDataJSON),
      authenticatorData: toBase64Url(response.authenticatorData),
      signature: toBase64Url(response.signature),
      userHandle: response.userHandle ? toBase64Url(response.userHandle) : null,
    },
  };
}

/** Whether this browser makes and uses passkeys: not every engine or context does. */
export function passkeysSupported(): boolean {
  return (
    'PublicKeyCredential' in globalThis &&
    typeof globalThis.navigator === 'object' &&
    'credentials' in globalThis.navigator
  );
}

/**
 * What the browser's refusal of a ceremony was: turned down by the reader or timed
 * out (`declined`), a passkey this device already holds for the account
 * (`present`), or something else.
 */
export function refusalOf(error: unknown): 'declined' | 'present' | undefined {
  if (!(error instanceof DOMException)) return undefined;
  if (error.name === 'NotAllowedError' || error.name === 'AbortError') return 'declined';
  if (error.name === 'InvalidStateError') return 'present';
  return undefined;
}
