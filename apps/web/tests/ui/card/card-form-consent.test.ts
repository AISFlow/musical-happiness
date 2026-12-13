/**
 * Component tests for `CardFormConsent` (`getCardFormConsent`):
 * - shown to board admins on cards submitted through an intake form (empty createdBy)
 * - hidden for non-admins, personal spaces, and cards without consent (404)
 * - shows retryable error when the server fails unexpectedly
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import CardFormConsent from '$lib/features/card/CardFormConsent.svelte';
import type { CardSummary } from '$lib/state/backend.ts';
import type { BoardForms, FormConsentRecord } from '$lib/state/board-form-types.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import { BackendError } from '$lib/state/problems.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const SAMPLE_CONSENT: FormConsentRecord = {
  acceptedAt: Date.UTC(2026, 9, 1, 9, 30),
  cardId: 'card-1',
  consentDigest: 'a1b2c3d4e5f6',
  consentText: 'I agree to the processing of my submission for review.',
  formId: 'form-1',
};

function fakeCard(overrides: Partial<CardSummary> = {}): CardSummary {
  return {
    id: 'card-1',
    containerId: 'board-1',
    parentId: 'board-1',
    type: 'card',
    title: 'Intake submission',
    createdBy: '',
    modifiedBy: '',
    createdAt: Date.UTC(2026, 9, 1, 9, 30),
    updatedAt: Date.UTC(2026, 9, 1, 9, 30),
    fields: { properties: {}, icon: '', isTemplate: false, contentOrder: [] },
    hasBody: false,
    tasksTotal: 0,
    tasksDone: 0,
    ...overrides,
  };
}

function fakeBoard(options: {
  canShare?: boolean;
  personal?: boolean;
  consent?: BoardForms['consent'];
}): BoardStore {
  const forms: BoardForms = {
    list: vi.fn(),
    create: vi.fn(),
    update: vi.fn(),
    rotate: vi.fn(),
    remove: vi.fn(),
    ...(options.consent ? { consent: options.consent } : {}),
  };
  return {
    boardId: 'board-1',
    canShare: options.canShare ?? true,
    board: { id: 'board-1', workspaceId: 'ws-1', isTemplate: false },
    workspace: {
      locale: 'en',
      regional: { timeZone: 'UTC', hourCycle: 'h23' },
      info: { id: 'ws-1', kind: options.personal ? 'personal' : 'shared' },
      backend: {
        boardForms: () => Promise.resolve(forms),
      },
    },
  } as unknown as BoardStore;
}

describe('CardFormConsent', () => {
  it('loads and displays the consent record for a board admin on an intake-form card', async () => {
    const consent = vi.fn().mockResolvedValue(SAMPLE_CONSENT);
    render(CardFormConsent, {
      props: { board: fakeBoard({ consent }), card: fakeCard() },
    });

    await waitFor(() => {
      expect(screen.getByTestId('card-form-consent')).toBeTruthy();
    });
    expect(consent).toHaveBeenCalledWith('ws-1', 'board-1', 'card-1', expect.any(AbortSignal));
    expect(screen.getByTestId('card-form-consent-text')).toHaveTextContent(
      SAMPLE_CONSENT.consentText,
    );
    expect(screen.getByTestId('card-form-consent-digest')).toHaveTextContent(
      SAMPLE_CONSENT.consentDigest,
    );
  });

  it('does not fetch or show consent for non-admins, personal spaces, or user-created cards', async () => {
    const consent = vi.fn().mockResolvedValue(SAMPLE_CONSENT);
    render(CardFormConsent, {
      props: { board: fakeBoard({ canShare: false, consent }), card: fakeCard() },
    });
    render(CardFormConsent, {
      props: { board: fakeBoard({ personal: true, consent }), card: fakeCard() },
    });
    render(CardFormConsent, {
      props: { board: fakeBoard({ consent }), card: fakeCard({ createdBy: 'user-1' }) },
    });
    await Promise.resolve();
    await Promise.resolve();
    expect(consent).not.toHaveBeenCalled();
    expect(screen.queryByTestId('card-form-consent')).toBeNull();
  });

  it('renders nothing on 404 and offers retry on transient failures', async () => {
    const missing = vi.fn().mockRejectedValue(new BackendError(404, { detail: 'no consent' }));
    render(CardFormConsent, {
      props: { board: fakeBoard({ consent: missing }), card: fakeCard() },
    });
    await waitFor(() => {
      expect(missing).toHaveBeenCalledOnce();
    });
    expect(screen.queryByTestId('card-form-consent')).toBeNull();
    expect(screen.queryByTestId('card-form-consent-error')).toBeNull();
    cleanup();

    const flaky = vi
      .fn()
      .mockRejectedValueOnce(new BackendError(500, { detail: 'temporary failure' }))
      .mockResolvedValueOnce(SAMPLE_CONSENT);
    render(CardFormConsent, {
      props: { board: fakeBoard({ consent: flaky }), card: fakeCard() },
    });
    await waitFor(() => {
      expect(screen.getByTestId('card-form-consent-error')).toBeTruthy();
    });
    await fireEvent.click(screen.getByTestId('card-form-consent-retry'));
    await waitFor(() => {
      expect(screen.getByTestId('card-form-consent')).toBeTruthy();
    });
    expect(flaky).toHaveBeenCalledTimes(2);
  });

  it('does not refetch consent when unrelated card fields update for the same card id', async () => {
    const consent = vi.fn().mockResolvedValue(SAMPLE_CONSENT);
    const board = fakeBoard({ consent });
    const { rerender } = render(CardFormConsent, {
      props: { board, card: fakeCard({ title: 'First title' }) },
    });

    await waitFor(() => {
      expect(screen.getByTestId('card-form-consent')).toBeTruthy();
    });
    expect(consent).toHaveBeenCalledTimes(1);

    await rerender({
      board,
      card: fakeCard({ title: 'Edited title', updatedAt: Date.UTC(2026, 9, 2, 10, 0) }),
    });
    await Promise.resolve();
    expect(consent).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId('card-form-consent')).toBeTruthy();
  });
});
