/**
 * Operator `/admin` OpenCode written approval panel (`OpencodeApprovalForm.svelte`):
 * shows that the instance organization needs no approval, records/updates an approval
 * with reference, dates, and audited reason, and withdraws an existing approval.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import OpencodeApprovalForm from '$lib/features/operator-admin/OpencodeApprovalForm.svelte';
import type {
  OperatorOpencodeApproval,
  OperatorOpencodeApprovalRequest,
} from '$lib/state/assistant.ts';

afterEach(cleanup);

describe('OpencodeApprovalForm', () => {
  it('explains that the instance organization needs no written approval', () => {
    const instance: OperatorOpencodeApproval = {
      orgId: 'org-1',
      name: 'Instance Org',
      isInstanceOrg: true,
      allowed: true,
    };
    render(OpencodeApprovalForm, {
      props: {
        approval: instance,
        locale: 'en-US',
        timeZone: 'UTC',
        save: vi.fn(),
        withdraw: vi.fn(),
      },
    });
    expect(screen.getByTestId('operator-opencode-status')).toHaveTextContent(
      /Instance organization/,
    );
    expect(screen.getByTestId('operator-opencode-instance-note')).toBeInTheDocument();
    expect(screen.queryByTestId('operator-opencode-form')).toBeNull();
  });

  it('records an approval with reference, dates, and reason', async () => {
    const unapproved: OperatorOpencodeApproval = {
      orgId: 'org-2',
      name: 'Customer Org',
      isInstanceOrg: false,
      allowed: false,
    };
    const save = vi.fn((req: OperatorOpencodeApprovalRequest) =>
      Promise.resolve<OperatorOpencodeApproval>({
        orgId: 'org-2',
        name: 'Customer Org',
        isInstanceOrg: false,
        allowed: true,
        approval: {
          reference: req.reference,
          approvedOn: req.approvedOn,
          ...(req.expiresOn ? { expiresOn: req.expiresOn } : {}),
          recordedBy: 'op-1',
          recordedAt: 1_800_000_000_000,
          active: true,
        },
      }),
    );
    render(OpencodeApprovalForm, {
      props: {
        approval: unapproved,
        locale: 'en-US',
        timeZone: 'UTC',
        save,
        withdraw: vi.fn(),
      },
    });

    await fireEvent.input(screen.getByTestId('operator-opencode-reference'), {
      target: { value: 'OpenCode Letter #2026-10' },
    });
    await fireEvent.input(screen.getByTestId('operator-opencode-approved-on'), {
      target: { value: '2026-12-01' },
    });
    await fireEvent.input(screen.getByTestId('operator-opencode-expires-on'), {
      target: { value: '2027-12-01' },
    });
    await fireEvent.input(screen.getByTestId('operator-opencode-reason'), {
      target: { value: 'Signed letter verified' },
    });
    await fireEvent.click(screen.getByTestId('operator-opencode-save'));

    await waitFor(() => {
      expect(save).toHaveBeenCalledWith({
        reference: 'OpenCode Letter #2026-10',
        approvedOn: '2026-12-01',
        expiresOn: '2027-12-01',
        reason: 'Signed letter verified',
      });
    });
    expect(await screen.findByTestId('operator-opencode-notice')).toHaveTextContent(/saved/i);
  });

  it('withdraws an existing approval with an audited reason', async () => {
    const approved: OperatorOpencodeApproval = {
      orgId: 'org-2',
      name: 'Customer Org',
      isInstanceOrg: false,
      allowed: true,
      approval: {
        reference: 'OpenCode Letter #2026-10',
        approvedOn: '2026-12-01',
        expiresOn: '2027-12-01',
        recordedBy: 'op-1',
        recordedAt: 1_800_000_000_000,
        active: true,
      },
    };
    const withdraw = vi.fn(() =>
      Promise.resolve<OperatorOpencodeApproval>({
        orgId: 'org-2',
        name: 'Customer Org',
        isInstanceOrg: false,
        allowed: false,
      }),
    );
    render(OpencodeApprovalForm, {
      props: {
        approval: approved,
        locale: 'en-US',
        timeZone: 'UTC',
        save: vi.fn(),
        withdraw,
      },
    });

    await fireEvent.input(screen.getByTestId('operator-opencode-withdraw-reason'), {
      target: { value: 'Contract ended' },
    });
    await fireEvent.click(screen.getByTestId('operator-opencode-withdraw'));

    await waitFor(() => {
      expect(withdraw).toHaveBeenCalledWith('Contract ended');
    });
    expect(await screen.findByTestId('operator-opencode-notice')).toHaveTextContent(/withdrawn/i);
  });

  it('shows an approval that starts later as not yet started, and a past one as expired', () => {
    const status = (approvedOn: string, expiresOn: string): string => {
      render(OpencodeApprovalForm, {
        props: {
          approval: {
            orgId: 'org-3',
            name: 'Later Org',
            isInstanceOrg: false,
            allowed: false,
            approval: {
              reference: 'OpenCode Letter #3',
              approvedOn,
              expiresOn,
              recordedBy: 'op-1',
              recordedAt: 1_800_000_000_000,
              active: false,
            },
          },
          locale: 'en-US',
          timeZone: 'UTC',
          save: vi.fn(),
          withdraw: vi.fn(),
        },
      });
      const text = screen.getByTestId('operator-opencode-status').textContent ?? '';
      cleanup();
      return text;
    };
    expect(status('2999-01-01', '2999-12-31')).toMatch(/Not yet started/);
    expect(status('2020-01-01', '2020-12-31')).toMatch(/Expired/);
  });
});
