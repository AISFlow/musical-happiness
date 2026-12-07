/**
 * WebDAV device tokens in account settings: canonical mount URLs, issuing a token once
 * with copyable URL & raw secret, listing metadata, revoking after confirmation, and
 * refusal translation.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import DavTokensSection from '$lib/features/account/DavTokensSection.svelte';
import { davRootUrl, davTokenProblemOf } from '$lib/features/account/dav-tokens.ts';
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
  createdAt: Date.UTC(2026, 10, 27),
  ...over,
});

function renderSection(
  options: {
    tokens?: DavToken[];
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
      hasOwnSpace: true,
      origin: 'https://fvoci.example',
    },
  });
  return { issue, revoke };
}

describe('dav-tokens helpers', () => {
  it('formats canonical personal and workspace WebDAV URLs', () => {
    expect(davRootUrl('https://fvoci.example/', undefined)).toBe(
      'https://fvoci.example/dav/personal/',
    );
    expect(davRootUrl('https://fvoci.example', 'ws-1')).toBe('https://fvoci.example/dav/w/ws-1/');
  });

  it('maps backend refusals to field-targeted localized errors', () => {
    const nameErr = new BackendError(400, {
      detail: 'bad name',
      errors: [refusedMember('name', 'bad', 'too_long')],
    });
    expect(davTokenProblemOf(nameErr).field).toBe('name');
    const disallowed = new BackendError(403, { detail: 'off', reason: 'api_tokens_disallowed' });
    expect(davTokenProblemOf(disallowed).text).toContain('WebDAV');
    const sso = new BackendError(401, { detail: 'sso', reason: 'password_sign_in_required' });
    expect(davTokenProblemOf(sso).text).toBe('My space opens with your password');
  });
});

describe('DavTokensSection', () => {
  it('shows personal URL, issues a device token once, and lists it', async () => {
    const { issue } = renderSection();
    expect(screen.getByTestId('dav-personal-url').textContent.trim()).toBe(
      'https://fvoci.example/dav/personal/',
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
      expiresInDays: undefined,
    });
    expect(screen.getByTestId('dav-token-raw').textContent.trim()).toBe('fvoci_dav_secret_value');
    expect(screen.getByTestId('dav-token-url').textContent.trim()).toBe(
      'https://fvoci.example/dav/personal/',
    );
    expect(screen.getAllByTestId('dav-token')).toHaveLength(1);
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
});
