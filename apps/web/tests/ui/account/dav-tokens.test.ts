/**
 * WebDAV device tokens in account settings: canonical mount URLs, issuing a token once
 * with copyable URL & raw secret, listing metadata, revoking after confirmation, and
 * refusal translation.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import DavTokensSection from '$lib/features/account/DavTokensSection.svelte';
import {
  davRootUrl,
  davScopesLabel,
  davTokenProblemOf,
  davVaultUrl,
} from '$lib/features/account/dav-tokens.ts';
import { BackendError, refusedMember } from '$lib/state/backend.ts';
import type { DavToken, IssuedDavToken, NewDavToken } from '$lib/state/dav-tokens.ts';

afterEach(cleanup);

const made = (over: Partial<DavToken> = {}): DavToken => ({
  id: 'dav-1',
  userId: 'me',
  orgId: 'org-1',
  orgName: 'Personal',
  name: 'MacBook Finder',
  tokenPrefix: 'fvoci_dav_abcdef',
  scopes: ['dav'],
  access: 'read_write',
  createdAt: Date.UTC(2026, 10, 27),
  ...over,
});

function renderSection(
  options: {
    tokens?: DavToken[];
    hasOwnSpace?: boolean;
    read?: () => Promise<DavToken[]>;
    issue?: (token: NewDavToken) => Promise<IssuedDavToken>;
    revoke?: (tokenId: string) => Promise<void>;
  } = {},
) {
  const issue = vi.fn(
    options.issue ??
      ((token: NewDavToken) =>
        Promise.resolve({
          token: 'fvoci_dav_secret_value',
          davToken: made({
            id: 'dav-2',
            name: token.name,
            workspaceId: token.workspaceId,
            workspaceName: token.workspaceId ? 'Studio' : undefined,
            scopes: token.scopes,
            access: token.access ?? 'read_write',
          }),
        })),
  );
  const revoke = vi.fn(options.revoke ?? (() => Promise.resolve()));
  render(DavTokensSection, {
    props: {
      read: options.read ?? (() => Promise.resolve(options.tokens ?? [])),
      issue,
      revoke,
      workspaces: [{ id: 'ws-1', name: 'Studio' }],
      hasOwnSpace: options.hasOwnSpace ?? true,
      origin: 'https://fvoci.example',
    },
  });
  return { issue, revoke };
}

describe('dav-tokens helpers', () => {
  it('formats canonical personal and workspace WebDAV file and vault URLs', () => {
    expect(davRootUrl('https://fvoci.example/', undefined)).toBe(
      'https://fvoci.example/dav/personal/',
    );
    expect(davRootUrl('https://fvoci.example', 'ws-1')).toBe('https://fvoci.example/dav/w/ws-1/');
    expect(davVaultUrl('https://fvoci.example/', undefined)).toBe(
      'https://fvoci.example/dav/vault/personal/',
    );
    expect(davVaultUrl('https://fvoci.example', 'ws-1')).toBe(
      'https://fvoci.example/dav/vault/w/ws-1/',
    );
    expect(davVaultUrl('https://fvoci.example///', 'ws/a b')).toBe(
      'https://fvoci.example/dav/vault/w/ws%2Fa%20b/',
    );
  });

  it('maps backend refusals to field-targeted localized errors', () => {
    const nameErr = new BackendError(400, {
      detail: 'bad name',
      errors: [refusedMember('name', 'too_long')],
    });
    expect(davTokenProblemOf(nameErr).field).toBe('name');
    const disallowed = new BackendError(403, { detail: 'off', reason: 'api_tokens_disallowed' });
    expect(davTokenProblemOf(disallowed).text).toContain('WebDAV');
    const sso = new BackendError(401, { detail: 'sso', reason: 'password_sign_in_required' });
    expect(davTokenProblemOf(sso).text).toBe('My space opens with your password');
  });

  it('omits Read-only from davScopesLabel when the token does not grant the dav scope', () => {
    expect(davScopesLabel(['dav'], 'read_only')).toBe('WebDAV files · Read-only');
    expect(davScopesLabel(['dav', 'library_sync'], 'read_only')).toBe(
      'WebDAV files · Read-only · Library sync',
    );
    expect(davScopesLabel(['library_sync'], 'read_only')).toBe('Library sync');
  });
});

describe('DavTokensSection', () => {
  it('shows personal URL, issues a device token once, and lists it', async () => {
    const { issue } = renderSection();
    expect(screen.getByTestId('dav-personal-url').textContent.trim()).toBe(
      'https://fvoci.example/dav/personal/',
    );
    expect(screen.getByTestId('dav-personal-vault-url').textContent.trim()).toBe(
      'https://fvoci.example/dav/vault/personal/',
    );

    await fireEvent.click(screen.getByTestId('dav-token-new'));
    const form = screen.getByTestId('dav-token-form');
    const nameInput = within(form).getByRole('textbox');
    await fireEvent.input(nameInput, { target: { value: 'Zotero iPad' } });
    await fireEvent.click(screen.getByTestId('dav-token-submit'));

    await waitFor(() => {
      expect(screen.getByTestId('dav-token-issued')).toBeTruthy();
    });
    expect(issue).toHaveBeenCalledWith({
      name: 'Zotero iPad',
      workspaceId: undefined,
      scopes: ['dav'],
      access: 'read_write',
      expiresInDays: 365,
    });
    expect(screen.getByTestId('dav-token-raw').textContent.trim()).toBe('fvoci_dav_secret_value');
    expect(screen.getByTestId('dav-token-url').textContent.trim()).toBe(
      'https://fvoci.example/dav/personal/',
    );
    expect(screen.getByTestId('dav-token-vault-url').textContent.trim()).toBe(
      'https://fvoci.example/dav/vault/personal/',
    );
    expect(screen.getAllByTestId('dav-token')).toHaveLength(1);
  });

  it('shows workspace file drive and Markdown vault URLs when issuing a workspace token', async () => {
    renderSection();
    await fireEvent.click(screen.getByTestId('dav-token-new'));
    const form = screen.getByTestId('dav-token-form');
    await fireEvent.input(within(form).getByRole('textbox'), {
      target: { value: 'Studio Obsidian' },
    });
    await fireEvent.change(within(form).getByLabelText('Access scope'), {
      target: { value: 'ws-1' },
    });
    await fireEvent.click(screen.getByTestId('dav-token-submit'));

    await waitFor(() => {
      expect(screen.getByTestId('dav-token-issued')).toBeTruthy();
    });
    expect(screen.getByTestId('dav-token-url').textContent.trim()).toBe(
      'https://fvoci.example/dav/w/ws-1/',
    );
    expect(screen.getByTestId('dav-token-vault-url').textContent.trim()).toBe(
      'https://fvoci.example/dav/vault/w/ws-1/',
    );
  });

  it('hides personal URLs when hasOwnSpace is false and hides issued WebDAV URLs for library_sync-only tokens', async () => {
    renderSection({ hasOwnSpace: false });
    expect(screen.queryByTestId('dav-personal-url')).toBeNull();
    expect(screen.queryByTestId('dav-personal-vault-url')).toBeNull();

    await fireEvent.click(screen.getByTestId('dav-token-new'));
    const form = screen.getByTestId('dav-token-form');
    await fireEvent.input(within(form).getByRole('textbox'), {
      target: { value: 'Zotero Metadata Only' },
    });
    const checkboxes = within(form).getAllByRole('checkbox');
    // Uncheck WebDAV files, check Library sync.
    if (checkboxes[0]) await fireEvent.click(checkboxes[0]);
    if (checkboxes[1]) await fireEvent.click(checkboxes[1]);
    await fireEvent.click(screen.getByTestId('dav-token-submit'));

    await waitFor(() => {
      expect(screen.getByTestId('dav-token-issued')).toBeTruthy();
    });
    expect(screen.getByTestId('dav-token-raw').textContent.trim()).toBe('fvoci_dav_secret_value');
    expect(screen.queryByTestId('dav-token-url')).toBeNull();
    expect(screen.queryByTestId('dav-token-vault-url')).toBeNull();
  });

  it('defaults expiry to 365 days and supports choosing 90 days or no expiration', async () => {
    const { issue } = renderSection();
    await fireEvent.click(screen.getByTestId('dav-token-new'));
    const form = screen.getByTestId('dav-token-form');
    const expirySelect = within(form).getByLabelText<HTMLSelectElement>('Expiration');
    expect(expirySelect.value).toBe('365');

    await fireEvent.change(expirySelect, { target: { value: 'none' } });
    expect(expirySelect.value).toBe('none');
    await fireEvent.change(expirySelect, { target: { value: '90' } });
    expect(expirySelect.value).toBe('90');

    const nameInput = within(form).getByRole('textbox');
    await fireEvent.input(nameInput, { target: { value: 'Quarter Backup' } });
    await fireEvent.click(screen.getByTestId('dav-token-submit'));

    await waitFor(() => {
      expect(issue).toHaveBeenCalledWith({
        name: 'Quarter Backup',
        workspaceId: undefined,
        scopes: ['dav'],
        access: 'read_write',
        expiresInDays: 90,
      });
    });
  });

  it('offers Read-only when issuing and marks read-only tokens in the list', async () => {
    const { issue } = renderSection({
      tokens: [
        made({ id: 'dav-rw', name: 'Work Laptop' }),
        made({ id: 'dav-ro', name: 'Nightly Backup', access: 'read_only' }),
      ],
    });
    await waitFor(() => {
      expect(screen.getAllByTestId('dav-token')).toHaveLength(2);
    });
    const rows = screen.getAllByTestId('dav-token');
    expect(rows[0]).not.toHaveTextContent('Read-only');
    expect(rows[1]).toHaveTextContent('Read-only');

    await fireEvent.click(screen.getByTestId('dav-token-new'));
    const form = screen.getByTestId('dav-token-form');
    const readOnlyChoice = within(form).getByLabelText('Read-only');
    await fireEvent.click(readOnlyChoice);
    await fireEvent.input(within(form).getByRole('textbox'), { target: { value: 'Mirror' } });
    await fireEvent.click(screen.getByTestId('dav-token-submit'));

    await waitFor(() => {
      expect(issue).toHaveBeenCalledWith({
        name: 'Mirror',
        workspaceId: undefined,
        scopes: ['dav'],
        access: 'read_only',
        expiresInDays: 365,
      });
    });
  });

  it('revokes an active device token after confirmation', async () => {
    const { revoke } = renderSection({
      tokens: [
        made({ id: 'dav-old', name: 'Old Laptop', workspaceId: 'ws-1', workspaceName: 'Studio' }),
      ],
    });
    await waitFor(() => {
      expect(screen.getByTestId('dav-token')).toBeTruthy();
    });
    const revokeBtn = within(screen.getByTestId('dav-token')).getByRole('button');
    await fireEvent.click(revokeBtn);
    const dialog = await screen.findByRole('alertdialog');
    const buttons = within(dialog).getAllByRole('button');
    const confirmBtn = buttons.at(-1);
    expect(confirmBtn).toBeDefined();
    if (confirmBtn) await fireEvent.click(confirmBtn);

    await waitFor(() => {
      expect(revoke).toHaveBeenCalledWith('dav-old');
    });
    await waitFor(() => {
      expect(screen.queryByTestId('dav-token')).toBeNull();
    });
  });

  it('keeps a token issued while the first read is out, reading the list again', async () => {
    const answers: ((list: DavToken[]) => void)[] = [];
    const first = new Promise<DavToken[]>((resolve) => answers.push(resolve));
    const read = vi
      .fn<() => Promise<DavToken[]>>()
      .mockReturnValueOnce(first)
      .mockResolvedValue([made({ id: 'dav-2', name: 'Zotero iPad' })]);
    renderSection({ read });

    await fireEvent.click(screen.getByTestId('dav-token-new'));
    const nameInput = within(screen.getByTestId('dav-token-form')).getByRole('textbox');
    await fireEvent.input(nameInput, { target: { value: 'Zotero iPad' } });
    await fireEvent.click(screen.getByTestId('dav-token-submit'));
    await waitFor(() => {
      expect(screen.getAllByTestId('dav-token')).toHaveLength(1);
    });

    // The first read started before the token was issued: its answer is not shown.
    answers[0]?.([]);
    await waitFor(() => {
      expect(read).toHaveBeenCalledTimes(2);
    });
    await waitFor(() => {
      expect(screen.getAllByTestId('dav-token')).toHaveLength(1);
    });
  });

  it('empties the device token list when refreshed after a password change', async () => {
    const read = vi
      .fn<() => Promise<DavToken[]>>()
      .mockResolvedValueOnce([made({ id: 'dav-live', name: 'MacBook Finder' })])
      .mockResolvedValueOnce([]);
    const { rerender } = render(DavTokensSection, {
      props: {
        read,
        issue: vi.fn(),
        revoke: vi.fn(),
        workspaces: [],
        hasOwnSpace: true,
        origin: 'https://fvoci.example',
        refreshKey: 0,
      },
    });
    await waitFor(() => {
      expect(screen.getAllByTestId('dav-token')).toHaveLength(1);
    });

    await rerender({
      read,
      issue: vi.fn(),
      revoke: vi.fn(),
      workspaces: [],
      hasOwnSpace: true,
      origin: 'https://fvoci.example',
      refreshKey: 1,
    });
    await waitFor(() => {
      expect(screen.queryByTestId('dav-token')).toBeNull();
    });
    expect(screen.getByText('You have no WebDAV device tokens.')).toBeTruthy();
  });

  it('does not restore a revoked token or show its secret when a delayed issuance resolves after refresh', async () => {
    let resolveIssue: ((issued: IssuedDavToken) => void) | undefined;
    const issue = vi.fn(
      () =>
        new Promise<IssuedDavToken>((resolve) => {
          resolveIssue = resolve;
        }),
    );
    const read = vi
      .fn<() => Promise<DavToken[]>>()
      .mockResolvedValueOnce([made({ id: 'dav-old', name: 'Existing Mac' })])
      .mockResolvedValue([]);
    const { rerender } = render(DavTokensSection, {
      props: {
        read,
        issue,
        revoke: vi.fn(),
        workspaces: [],
        hasOwnSpace: true,
        origin: 'https://fvoci.example',
        refreshKey: 0,
      },
    });
    await waitFor(() => {
      expect(screen.getAllByTestId('dav-token')).toHaveLength(1);
    });

    await fireEvent.click(screen.getByTestId('dav-token-new'));
    const nameInput = within(screen.getByTestId('dav-token-form')).getByRole('textbox');
    await fireEvent.input(nameInput, { target: { value: 'Raced Laptop' } });
    await fireEvent.click(screen.getByTestId('dav-token-submit'));
    expect(issue).toHaveBeenCalledOnce();

    // Password change completes while issuance is still in flight; list refreshes to empty.
    await rerender({
      read,
      issue,
      revoke: vi.fn(),
      workspaces: [],
      hasOwnSpace: true,
      origin: 'https://fvoci.example',
      refreshKey: 1,
    });
    await waitFor(() => {
      expect(screen.queryByTestId('dav-token')).toBeNull();
    });

    // The delayed issuance response arrives for the token that was already revoked by the password change.
    resolveIssue?.({
      token: 'fvoci_dav_revoked_secret',
      davToken: made({ id: 'dav-raced', name: 'Raced Laptop' }),
    });

    await waitFor(() => {
      expect(read).toHaveBeenCalledTimes(3);
    });
    expect(screen.queryByTestId('dav-token')).toBeNull();
    expect(screen.queryByTestId('dav-token-issued')).toBeNull();
    expect(screen.queryByText('fvoci_dav_revoked_secret')).toBeNull();
  });
});
