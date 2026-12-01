/**
 * Component tests for `/admin` (`OperatorAdminPage`):
 * - statutory metadata-only notice banner (Korean & English)
 * - step-up password confirmation gate
 * - 4 operational tabs, monthly inspection, policy version update,
 *   mandatory-reason search, and username-confirmed immediate erasure.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import OperatorAdminPage from '$lib/features/operator-admin/OperatorAdminPage.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { ensureSeedComplianceLogs, MemoryOperatorAdmin } from '$lib/state/memory/operator.ts';
import { loadTemplates, seedWorld } from '$lib/state/memory/seed.ts';
import { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';

afterEach(() => {
  cleanup();
  void setLocale('en', { reload: false });
});

async function setupOperatorPage() {
  const { world, readerId } = seedWorld(await loadTemplates());
  world.passwords.set(readerId, 'operator-pass-1234');
  ensureSeedComplianceLogs(world, readerId);
  const backend = new MemoryBackend(world, readerId);
  const api = new MemoryOperatorAdmin(world, readerId);
  const store = new OperatorAdminStore(api);
  await store.load();
  const otherId = [...world.users.keys()].find((id) => id !== readerId);
  const otherUsername = otherId ? world.users.get(otherId)?.username : undefined;
  if (!otherUsername) throw new Error('expected second user');
  return { world, backend, store, otherUsername };
}

describe('OperatorAdminPage', () => {
  it('shows the Korean statutory scope notice, unlocks via step-up password, and runs overview & subject flows', async () => {
    void setLocale('ko', { reload: false });
    const { backend, store, otherUsername } = await setupOperatorPage();
    expect(store.status).toBe('stepUp');

    const onGoHome = vi.fn();
    render(OperatorAdminPage, {
      props: {
        store,
        username: 'hana',
        locale: 'ko',
        timeZone: 'Asia/Seoul',
        homeHref: '/',
        onGoHome,
        onConfirmPassword: async (password: string) => {
          await backend.confirmPassword(password);
          await store.afterStepUpConfirmed();
        },
      },
    });

    expect(screen.getByTestId('operator-scope-notice')).toHaveTextContent(
      '이 콘솔은 법정 운영 메타데이터만 다루며, 고객 보드·위키·학습·개인 공간·일기 본문은 기술적으로 열람할 수 없습니다.',
    );

    // Wrong password shows error inline.
    await fireEvent.input(screen.getByTestId('operator-step-up-password'), {
      target: { value: 'wrong-pass' },
    });
    await fireEvent.submit(screen.getByTestId('operator-step-up-form'));
    await waitFor(() => {
      expect(screen.getByTestId('operator-step-up-problem')).toHaveTextContent(
        '비밀번호가 일치하지 않습니다.',
      );
    });

    // Valid password unlocks the 4-tab console.
    await fireEvent.input(screen.getByTestId('operator-step-up-password'), {
      target: { value: 'operator-pass-1234' },
    });
    await fireEvent.submit(screen.getByTestId('operator-step-up-form'));

    await waitFor(() => {
      expect(screen.getByTestId('operator-overview-tab')).toBeInTheDocument();
    });
    expect(screen.getByTestId('operator-uninspected-badge')).toBeInTheDocument();

    // Sign off monthly inspection.
    await fireEvent.input(screen.getByTestId('operator-inspect-note'), {
      target: { value: '4월 정기 점검 완료' },
    });
    await fireEvent.click(screen.getByTestId('operator-inspect-submit'));
    await waitFor(() => {
      expect(screen.getByTestId('operator-inspect-status')).toBeInTheDocument();
    });

    // Switch to Tab 2 (Data Subject Rights) and search with mandatory reason.
    await fireEvent.click(screen.getByTestId('operator-tab-subjects'));
    await waitFor(() => {
      expect(screen.getByTestId('operator-subjects-tab')).toBeInTheDocument();
    });
    await fireEvent.input(screen.getByTestId('operator-search-query'), {
      target: { value: otherUsername },
    });
    await fireEvent.input(screen.getByTestId('operator-search-reason'), {
      target: { value: '정보주체 파기 요청 #9' },
    });
    await fireEvent.click(screen.getByTestId('operator-search-submit'));
    await waitFor(() => {
      expect(screen.getByTestId('operator-subject-card')).toBeInTheDocument();
    });

    // Immediate erase requires typing the exact username.
    await fireEvent.input(screen.getByTestId('operator-action-reason'), {
      target: { value: '즉시 파기 처리 #9' },
    });
    await fireEvent.click(screen.getByTestId('operator-action-erase'));
    await waitFor(() => {
      expect(screen.getByTestId('operator-erase-dialog')).toBeInTheDocument();
    });
    expect(screen.getByTestId('operator-erase-confirm')).toBeDisabled();
    await fireEvent.input(screen.getByTestId('operator-erase-username-input'), {
      target: { value: otherUsername },
    });
    expect(screen.getByTestId('operator-erase-confirm')).toBeEnabled();
    await fireEvent.click(screen.getByTestId('operator-erase-confirm'));
    await waitFor(() => {
      expect(screen.getByTestId('operator-erase-status')).toBeInTheDocument();
    });
  });
});
