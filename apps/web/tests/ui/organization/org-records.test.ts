/**
 * The records of the organization screen after its audit log is saved: a read of them
 * that fails is said beside them, with a way to read them again, and the export, whose
 * file was saved, is not told as one that failed.
 */
import { cleanup, fireEvent, render, screen, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import OrgPage from '$lib/features/organization/OrgPage.svelte';
import type { AuditRecord } from '$lib/logic/audit.ts';
import { saveBlob } from '$lib/save.ts';
import { BackendError } from '$lib/state/backend.ts';
import { OrgAdmin } from '$lib/state/org-admin.svelte.ts';
import type { Organizations } from '$lib/state/organization.ts';

vi.mock(import('$lib/save.ts'), async (original) => ({ ...(await original()), saveBlob: vi.fn() }));

afterEach(cleanup);

const EXPORTED: AuditRecord = {
  id: 'r1',
  action: 'org_audit_exported',
  actor: { kind: 'person', id: 'u1', username: 'ada', displayName: 'Ada' },
  subject: null,
  targetId: 'o1',
  targetName: null,
  createdAt: Date.UTC(2026, 11, 12),
  changes: [],
  issuer: null,
  tokenPrefix: null,
  identity: null,
};

describe('the records after the audit log is saved', () => {
  it('says a failed read of them, keeps the file saved, and reads them again', async () => {
    const records = vi
      .fn<Organizations['records']>()
      .mockResolvedValueOnce([])
      .mockRejectedValueOnce(new BackendError(500))
      .mockResolvedValueOnce([EXPORTED]);
    const api = {
      organization: () =>
        Promise.resolve({ id: 'o1', name: 'Acme', publicLinks: true, defaultWorkspaceId: 'w1' }),
      workspaces: () => Promise.resolve([]),
      members: () => Promise.resolve({ members: [], nextCursor: null }),
      records,
      oidcProvider: () => Promise.resolve(undefined),
      usage: () => new Promise(() => undefined),
      exportAudit: () => Promise.resolve({ bytes: new Blob(['{}\n']), name: 'audit-log.jsonl' }),
    } as unknown as Organizations;
    const admin = new OrgAdmin(api, 'o1');
    await admin.load();
    // As a plan that allows the export is read.
    admin.canExportAuditLog = true;
    render(OrgPage, {
      props: {
        admin,
        locale: 'en-US',
        meId: 'u1',
        homeHref: '/',
        workspaceHref: (id: string) => `/w/${id}`,
        onSsoSignIn: () => Promise.resolve(),
      },
    });

    const section = screen.getByRole('region', { name: 'Records' });
    await fireEvent.click(within(section).getByTestId('org-audit-export'));
    expect(await within(section).findByRole('alert')).toHaveTextContent(
      'This could not be loaded.',
    );
    expect(saveBlob).toHaveBeenCalledOnce();
    expect(within(section).queryByTestId('org-audit-export-problem')).toBeNull();

    await fireEvent.click(within(section).getByRole('button', { name: 'Try again' }));
    expect(
      await within(section).findByText('Ada (@ada) exported the organization audit log'),
    ).toBeInTheDocument();
    expect(within(section).queryByRole('alert')).toBeNull();
    expect(records).toHaveBeenCalledTimes(3);
  });
});
