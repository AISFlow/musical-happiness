/**
 * Passkeys, the step-up of the session and an organization's deletion over HTTP,
 * with the browser's own prompt (`navigator.credentials`) between a ceremony's
 * options and its answer. Fetched as its own chunk the first time
 * (`ServerRequests.security`).
 */
import {
  assertionOf,
  creationOptionsOf,
  registrationOf,
  requestOptionsOf,
} from '../logic/webauthn.ts';
import type {
  OrgDeletion,
  OrgPasskeyPolicy,
  Passkey,
  Security,
  StepUpState,
} from '../state/security.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { orgDeletionOf } from './org-deletions.ts';

const PASSKEYS = '/api/v1/users/me/passkeys';
const PASSKEY = '/api/v1/users/me/passkeys/{passkeyId}';

function passkeyOf(passkey: Schemas['Passkey']): Passkey {
  return {
    id: passkey.id,
    label: passkey.label,
    createdAt: passkey.createdAt,
    ...(typeof passkey.lastUsedAt === 'number' ? { lastUsedAt: passkey.lastUsedAt } : {}),
    transports: passkey.transports,
    backedUp: passkey.backedUp,
  };
}

/** What the browser made; none at all is the reader turning it down. */
function publicKeyOf(credential: Credential | null): PublicKeyCredential {
  if (credential instanceof PublicKeyCredential) return credential;
  throw new DOMException('the browser made no passkey', 'NotAllowedError');
}

export class ServerSecurity implements Security {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  async passkeys(): Promise<Passkey[]> {
    return (await this.#http.request<Schemas['Passkey'][]>(PASSKEYS)).map(passkeyOf);
  }

  async addPasskey(label: string): Promise<Passkey> {
    const options = await this.#http.request<Schemas['PasskeyCreationOptions']>(
      '/api/v1/users/me/passkeys/options',
      {},
      { method: 'POST' },
    );
    const made = publicKeyOf(
      await navigator.credentials.create({ publicKey: creationOptionsOf(options) }),
    );
    const json: Schemas['NewPasskey'] = { label, credential: registrationOf(made) };
    return passkeyOf(
      await this.#http.request<Schemas['Passkey']>(PASSKEYS, {}, { method: 'POST', json }),
    );
  }

  async renamePasskey(passkeyId: string, label: string): Promise<void> {
    const json: Schemas['PasskeyRename'] = { label };
    await this.#http.request(PASSKEY, { passkeyId }, { method: 'PATCH', json });
  }

  async removePasskey(passkeyId: string): Promise<void> {
    await this.#http.request(PASSKEY, { passkeyId }, { method: 'DELETE' });
  }

  async stepUpState(): Promise<StepUpState> {
    const state = await this.#http.request<Schemas['StepUpState']>('/api/v1/users/me/step-up');
    return {
      password: state.password,
      passkey: state.passkey,
      ...(typeof state.steppedUpAt === 'number' ? { steppedUpAt: state.steppedUpAt } : {}),
      ...(state.method ? { method: state.method } : {}),
      windowMillis: state.windowMillis,
    };
  }

  /** The browser's signature over the challenge of `optionsPath`, as the server takes it. */
  async #signed(
    optionsPath: '/api/v1/users/me/step-up/passkey/options' | '/api/v1/login/passkey/options',
  ): Promise<Schemas['PasskeyAssertion']> {
    const options = await this.#http.request<Schemas['PasskeyRequestOptions']>(
      optionsPath,
      {},
      { method: 'POST' },
    );
    return assertionOf(
      publicKeyOf(await navigator.credentials.get({ publicKey: requestOptionsOf(options) })),
    );
  }

  async stepUpWithPasskey(): Promise<void> {
    const json = await this.#signed('/api/v1/users/me/step-up/passkey/options');
    // The session goes on under a new token, as after `confirmPassword`.
    await this.#http.request(
      '/api/v1/users/me/step-up/passkey',
      {},
      { method: 'POST', json, rotates: true },
    );
  }

  async signInWithPasskey(): Promise<void> {
    const json = await this.#signed('/api/v1/login/passkey/options');
    await this.#http.request('/api/v1/login/passkey', {}, { method: 'POST', json });
  }

  async orgDeletion(orgId: string): Promise<OrgDeletion> {
    return orgDeletionOf(
      await this.#http.request<Schemas['OrgDeletion']>('/api/v1/org/{orgId}/deletion', { orgId }),
    );
  }

  async scheduleOrgDeletion(orgId: string, name: string): Promise<OrgDeletion> {
    const json: Schemas['ScheduleOrgDeletionRequest'] = { organizationName: name };
    return orgDeletionOf(
      await this.#http.request<Schemas['OrgDeletion']>(
        '/api/v1/org/{orgId}/deletion',
        { orgId },
        { method: 'POST', json },
      ),
    );
  }

  async cancelOrgDeletion(orgId: string): Promise<void> {
    await this.#http.request(
      '/api/v1/users/me/organization-deletions/{orgId}',
      { orgId },
      { method: 'DELETE' },
    );
  }

  async orgPasskeyPolicy(orgId: string): Promise<OrgPasskeyPolicy> {
    return this.#http.request<Schemas['OrgPasskeyPolicy']>('/api/v1/org/{orgId}/passkey-policy', {
      orgId,
    });
  }

  async setOrgPasskeyPolicy(orgId: string, required: boolean): Promise<OrgPasskeyPolicy> {
    const json: Schemas['OrgPasskeyPolicyChange'] = { required };
    return this.#http.request<Schemas['OrgPasskeyPolicy']>(
      '/api/v1/org/{orgId}/passkey-policy',
      { orgId },
      { method: 'PUT', json },
    );
  }
}
