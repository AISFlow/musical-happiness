/**
 * Changing the password in WorkspaceShellHost waits for `passwordChanged` (`confirmPassword`)
 * before refreshing the WebDAV device token list, so the list read never races against the
 * second session cookie rotation and signs the user out with a 401.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { Administered } from '../../../src/app/administered.svelte.ts';
import { Router } from '../../../src/app/router.svelte.ts';
import WorkspaceShellHost from '../../../src/app/WorkspaceShellHost.svelte';
import { isOwnSpace, type Account } from '$lib/state/backend.ts';
import type { DavToken } from '$lib/state/dav-tokens.ts';

import { loadTemplates, openFirstBoard, setup } from '../../state/support.ts';

beforeEach(() => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe = vi.fn();
      unobserve = vi.fn();
      disconnect = vi.fn();
    },
  );
});

afterEach(cleanup);

const liveToken: DavToken = {
  id: 'dav-1',
  userId: 'me',
  orgId: 'org-1',
  orgName: 'Personal',
  name: 'Mac Finder',
  tokenPrefix: 'fvoci_dav_abcdef',
  scopes: ['dav'],
  access: 'read_write',
  createdAt: Date.UTC(2026, 10, 27),
};

describe('WorkspaceShellHost password change and WebDAV token refresh ordering', () => {
  it('waits for confirmPassword to settle before refreshing the WebDAV token list', async () => {
    const made = await openFirstBoard(setup(await loadTemplates()));
    const { workspace } = made;
    const own = workspace.workspaces.find(isOwnSpace);
    if (!own) throw new Error('missing own space');
    await workspace.enter(own.id);

    // Simulate an OIDC session whose own space asks for password confirmation after password change.
    const originalWorkspaces = workspace.backend.workspaces.bind(workspace.backend);
    let confirmed = false;
    workspace.backend.workspaces = async () =>
      (await originalWorkspaces()).map((item) =>
        isOwnSpace(item) && !confirmed ? { ...item, passwordRequired: true } : item,
      );
    let resolveConfirm: (() => void) | undefined;
    const confirmPassword = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveConfirm = () => {
            confirmed = true;
            resolve();
          };
        }),
    );
    workspace.backend.confirmPassword = confirmPassword;

    const listTokens = vi
      .fn<() => Promise<DavToken[]>>()
      .mockResolvedValueOnce([liveToken])
      .mockResolvedValueOnce([liveToken])
      .mockResolvedValue([]);
    const changePassword = vi.fn(() => Promise.resolve());

    const account = {
      changePassword,
      linkedIdentities: () => Promise.resolve({ hasPassword: true, identities: [] }),
      legalPolicy: () => Promise.resolve({ termsVersion: '', privacyVersion: '' }),
      legalLinks: () => Promise.resolve({}),
      loginOptions: () => Promise.resolve({ registrationOpen: false, mailEnabled: false }),
      orgDeletionsWaiting: () => Promise.resolve([]),
      apiTokens: () => Promise.resolve([]),
      passkeys: () => Promise.resolve([]),
      davTokens: () =>
        Promise.resolve({
          list: listTokens,
          issue: () => Promise.reject(new Error('not used')),
          revoke: () => Promise.reject(new Error('not used')),
        }),
    } as unknown as Account;
    const administered = {
      orgId: undefined,
      started: () => undefined,
      left: () => undefined,
    } as unknown as Administered;

    const router = new Router('');
    router.go({ workspaceId: own.id }, { replace: true });

    render(WorkspaceShellHost, {
      workspace,
      account,
      organizations: undefined,
      administered,
      router,
      initialSearch: '',
      openWorkspaces: [],
      refused: null,
      onClearRefusal: () => undefined,
      justLinked: false,
      linkedAsked: false,
      onOpenLinked: () => undefined,
      settingsOpen: true,
      signedIn: <T>(doing: () => Promise<T>) => doing(),
      onProvider: () => Promise.resolve(),
      onSignOut: () => undefined,
      onLeaveAccount: () => undefined,
    });

    // Wait for DavTokensSection in Account settings to mount and perform its initial read.
    const davSection = await screen.findByTestId('dav-tokens', {}, { timeout: 5000 });
    await waitFor(() => {
      expect(within(davSection).getAllByTestId('dav-token')).toHaveLength(1);
    });
    const readsBeforeOpen = listTokens.mock.calls.length;

    // Open PasswordChange (which reads count once) and submit.
    const pwSection = screen.getByTestId('password-change');
    await fireEvent.click(within(pwSection).getByRole('button', { name: 'Change password' }));
    await waitFor(() => {
      expect(listTokens.mock.calls.length).toBeGreaterThan(readsBeforeOpen);
    });
    const readsBeforeSubmit = listTokens.mock.calls.length;

    await fireEvent.input(within(pwSection).getByLabelText('Current password'), {
      target: { value: 'Old-Pass-1!' },
    });
    await fireEvent.input(within(pwSection).getByLabelText('New password'), {
      target: { value: 'New-Pass-2!' },
    });
    await fireEvent.input(within(pwSection).getByLabelText('Confirm password'), {
      target: { value: 'New-Pass-2!' },
    });
    await fireEvent.click(within(pwSection).getByRole('button', { name: 'Change password' }));

    await waitFor(() => {
      expect(confirmPassword).toHaveBeenCalledOnce();
    });
    // While confirmPassword is still rotating the session cookie, DavTokensSection must NOT refresh yet.
    expect(listTokens).toHaveBeenCalledTimes(readsBeforeSubmit);

    resolveConfirm?.();
    await waitFor(() => {
      expect(listTokens).toHaveBeenCalledTimes(readsBeforeSubmit + 1);
    });
    await waitFor(() => {
      expect(within(davSection).queryByTestId('dav-token')).toBeNull();
    });
  });
});
