/**
 * Regression tests for step-up dialog attempt/policy races, passkeys section load
 * ordering and button locks, org danger zone load ordering, and passwordless operator
 * passkey step-up presentation.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import StepUpDialog from '$lib/components/step-up/StepUpDialog.svelte';
import { StepUpPrompt } from '$lib/components/step-up/step-up-prompt.svelte.ts';
import PasskeysSection from '$lib/features/account/PasskeysSection.svelte';
import OperatorStepUpGate from '$lib/features/operator-admin/OperatorStepUpGate.svelte';
import OrgDangerZone from '$lib/features/organization/OrgDangerZone.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import type { OrgDeletion, OrgPasskeyPolicy, Passkey, Security } from '$lib/state/security.ts';

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (error: unknown) => void;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

beforeEach(() => {
  void setLocale('en', { reload: false });
  vi.stubGlobal('PublicKeyCredential', () => undefined);
  Object.defineProperty(navigator, 'credentials', {
    configurable: true,
    value: { create: vi.fn(), get: vi.fn() },
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe('StepUpDialog race protection', () => {
  it('ignores a stale in-flight password attempt after closing and reopening as passkeyOnly', async () => {
    const prompt = new StepUpPrompt();
    const firstAttempt = deferred<undefined>();
    const onPassword = vi.fn(async () => {
      await firstAttempt.promise;
    });
    render(StepUpDialog, {
      prompt,
      ways: () => Promise.resolve({ password: true, passkey: true }),
      onPassword,
      onPasskey: () => Promise.resolve(),
      describe: () => 'failed',
    });

    const firstAsk = prompt.ask(false);
    flushSync();
    const input = await screen.findByTestId('step-up-password');
    await fireEvent.input(input, { target: { value: 'secret-1234' } });
    await fireEvent.click(screen.getByTestId('step-up-submit'));
    expect(onPassword).toHaveBeenCalledTimes(1);

    // Close first prompt and reopen immediately requiring passkeyOnly.
    prompt.closed();
    await expect(firstAsk).resolves.toBe(false);
    let secondSettled = false;
    const secondAsk = prompt.ask(true).then((ok) => {
      secondSettled = true;
      return ok;
    });
    flushSync();
    await waitFor(() => {
      expect(screen.getByTestId('step-up-passkey')).toBeEnabled();
      expect(screen.queryByTestId('step-up-password')).toBeNull();
    });

    // Late resolution of the cancelled password attempt must not settle the passkeyOnly prompt.
    firstAttempt.resolve(undefined);
    await Promise.resolve();
    await Promise.resolve();
    expect(secondSettled).toBe(false);
    expect(prompt.open).toBe(true);

    prompt.closed();
    await expect(secondAsk).resolves.toBe(false);
  });

  it('reloads offered methods when prompt.ask(true) replaces an already-open password prompt', async () => {
    const prompt = new StepUpPrompt();
    render(StepUpDialog, {
      prompt,
      ways: () => Promise.resolve({ password: true, passkey: true }),
      onPassword: () => Promise.resolve(),
      onPasskey: () => Promise.resolve(),
      describe: () => 'failed',
    });

    const first = prompt.ask(false);
    flushSync();
    await screen.findByTestId('step-up-password');

    const second = prompt.ask(true);
    flushSync();
    await expect(first).resolves.toBe(false);
    await waitFor(() => {
      expect(screen.queryByTestId('step-up-password')).toBeNull();
      expect(screen.getByTestId('step-up-passkey')).toBeInTheDocument();
    });

    prompt.closed();
    await expect(second).resolves.toBe(false);
  });
});

describe('PasskeysSection sequencing and row locks', () => {
  const key = (id: string, label: string): Passkey => ({
    id,
    label,
    createdAt: Date.UTC(2026, 0, 1),
    backedUp: false,
    transports: [],
  });

  it('ignores a stale initial load that resolves after a newer post-mutation load and disables row buttons while working', async () => {
    const initialLoad = deferred<Passkey[]>();
    const afterAddLoad = deferred<Passkey[]>();
    const addCeremony = deferred<Passkey>();
    let loadCalls = 0;

    const security = {
      passkeys: vi.fn(() => {
        loadCalls += 1;
        return loadCalls === 1 ? initialLoad.promise : afterAddLoad.promise;
      }),
      addPasskey: vi.fn(() => addCeremony.promise),
      renamePasskey: vi.fn(() => Promise.resolve()),
      removePasskey: vi.fn(() => Promise.resolve()),
      stepUpState: vi.fn(() =>
        Promise.resolve({ password: true, passkey: false, windowMillis: 900_000 }),
      ),
      stepUpWithPasskey: vi.fn(() => Promise.resolve()),
    } as unknown as Security;

    render(PasskeysSection, {
      security: () => Promise.resolve(security),
      signedIn: <T>(doing: () => Promise<T>) => doing(),
      confirmPassword: () => Promise.resolve(),
    });

    // Resolve initial load with 1 key so row buttons render.
    initialLoad.resolve([key('k1', 'Old Key')]);
    await screen.findByText('Old Key');

    // Start adding a new key: row Rename/Remove buttons must be disabled while working.
    await fireEvent.input(screen.getByTestId('passkey-name'), { target: { value: 'New Key' } });
    await fireEvent.click(screen.getByTestId('passkey-add'));
    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Rename: Old Key' })).toBeDisabled();
      expect(screen.getByTestId('passkey-remove')).toBeDisabled();
    });

    // Finish add -> triggers load #2, which resolves before an overlapping retry would.
    addCeremony.resolve(key('k2', 'New Key'));
    afterAddLoad.resolve([key('k1', 'Old Key'), key('k2', 'New Key')]);
    await screen.findByText('New Key');
    expect(screen.getByRole('button', { name: 'Rename: Old Key' })).toBeEnabled();
  });

  it('discards an earlier load response that resolves after a later load', async () => {
    const first = deferred<Passkey[]>();
    const second = deferred<Passkey[]>();
    let calls = 0;
    const security = {
      passkeys: vi.fn(() => {
        calls += 1;
        return calls === 1 ? first.promise : second.promise;
      }),
      addPasskey: vi.fn(() => Promise.resolve(key('k2', 'Fresh Key'))),
      stepUpState: vi.fn(() =>
        Promise.resolve({ password: true, passkey: false, windowMillis: 900_000 }),
      ),
      stepUpWithPasskey: vi.fn(() => Promise.resolve()),
    } as unknown as Security;

    render(PasskeysSection, {
      security: () => Promise.resolve(security),
      signedIn: <T>(doing: () => Promise<T>) => doing(),
      confirmPassword: () => Promise.resolve(),
    });

    await fireEvent.input(screen.getByTestId('passkey-name'), { target: { value: 'Fresh Key' } });
    await fireEvent.click(screen.getByTestId('passkey-add'));
    await waitFor(() => {
      expect(calls).toBe(2);
    });

    second.resolve([key('k2', 'Fresh Key')]);
    await screen.findByText('Fresh Key');

    // Now the stale initial load resolves with an empty list: must be ignored.
    first.resolve([]);
    await Promise.resolve();
    await Promise.resolve();
    expect(screen.getByText('Fresh Key')).toBeInTheDocument();
  });
});

describe('OrgDangerZone sequencing', () => {
  const deletionFor = (orgId: string, name: string): OrgDeletion => ({
    orgId,
    name,
    graceDays: 30,
    requirePasskey: false,
  });
  const policyFor = (required: boolean): OrgPasskeyPolicy => ({
    required,
    canRequire: true,
  });

  it('ignores stale org-A load responses after orgId changes to org-B', async () => {
    const orgADel = deferred<OrgDeletion>();
    const orgAPol = deferred<OrgPasskeyPolicy>();
    const security = {
      orgDeletion: vi.fn((id: string) =>
        id === 'org-a' ? orgADel.promise : Promise.resolve(deletionFor('org-b', 'Beta')),
      ),
      orgPasskeyPolicy: vi.fn((id: string) =>
        id === 'org-a' ? orgAPol.promise : Promise.resolve(policyFor(true)),
      ),
    } as unknown as Security;

    const view = render(OrgDangerZone, {
      orgId: 'org-a',
      security: () => Promise.resolve(security),
      guarded: <T>(action: () => Promise<T>) => action(),
      onDeleted: () => undefined,
    });

    await view.rerender({
      orgId: 'org-b',
      security: () => Promise.resolve(security),
      guarded: <T>(action: () => Promise<T>) => action(),
      onDeleted: () => undefined,
    });
    await screen.findByText(/Beta/);

    orgADel.resolve(deletionFor('org-a', 'Alpha'));
    orgAPol.resolve(policyFor(false));
    await Promise.resolve();
    await Promise.resolve();
    expect(screen.queryByText(/Alpha/)).toBeNull();
    expect(screen.getByText(/Beta/)).toBeInTheDocument();
  });
});

describe('OperatorStepUpGate passwordless passkey handling', () => {
  it('hides operator_err_password_not_set when passkey step-up is offered', () => {
    render(OperatorStepUpGate, {
      mode: 'inline',
      username: 'oidc-op',
      hasPassword: false,
      onConfirm: () => Promise.resolve(),
      onPasskey: () => Promise.resolve(),
    });
    expect(screen.getByTestId('operator-step-up-passkey')).toBeInTheDocument();
    expect(screen.getByTestId('operator-step-up-problem')).toHaveTextContent('');
    expect(screen.queryByTestId('operator-step-up-form')).toBeNull();
  });

  it('shows operator_err_password_not_set when passwordless without passkey step-up', () => {
    render(OperatorStepUpGate, {
      mode: 'inline',
      username: 'oidc-op',
      hasPassword: false,
      onConfirm: () => Promise.resolve(),
      onPasskey: undefined,
    });
    expect(screen.getByTestId('operator-step-up-problem')).not.toHaveTextContent('');
  });
});
