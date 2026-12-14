/**
 * Behavioral tests for Wave 31B-1 UI primitives, overlays, and shared page-chrome components:
 * - Triggerless focus return on `AlertDialog`, `Sheet`, and `Dialog` (including Safari pointerdown & `ActionMenu` `withDialogOpener`)
 * - `Dialog.Title` / `Sheet.Title` `pr-10` close-button clearance
 * - `ConfirmDialog` `alertdialog` initial focus contract, `working` Escape/dismiss lock, and async `onConfirm`
 * - `PageBannerHeader` capture-phase Escape inside an enclosing Dialog, focus return, and file-input `aria-busy`
 * - `ActionMenu` compact sheet initial focus, roving `tabindex`, line-tool stepping, and destructive class tone
 * - `Tabs` single-line no-wrap horizontal scroll and inset focus ring discipline
 * - `SubmitButton` persistent `role="status"` live region without redundant `aria-disabled`
 * - `StepUpDialog` scoped `aria-busy` on only the active authentication method
 * - `PageHeaderBar` (`titleContent` heading semantics, default `"More"` overflow label, persistent `liveStatus`)
 * - `EmptyState`, `PageLoadingSkeleton` (`role="status"` outside `aria-busy`), `ProblemAlert`, `FoldHeading`
 * - `Problems` snackbar independent hover/focus pause and keyboard-dismiss focus handoff / non-sticky pause
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import Problems from '../../src/app/Problems.svelte';
import StepUpDialog from '$lib/components/step-up/StepUpDialog.svelte';
import { StepUpPrompt } from '$lib/components/step-up/step-up-prompt.svelte.ts';
import {
  defaultAppearance,
  type PageAppearance,
  type PageBannerHost,
} from '$lib/logic/appearance.ts';
import { BackendError } from '$lib/state/backend.ts';

import { setup } from '../state/support.ts';
import W31bPrimitivesHarness from './W31bPrimitivesHarness.svelte';

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  cleanup();
});

function createBannerHost(overrides: Partial<PageBannerHost> = {}): PageBannerHost {
  let current: PageAppearance = {
    ...defaultAppearance(
      '01930000-0000-7000-8000-00000000a001',
      'block',
      '01930000-0000-7000-8000-00000000a002',
    ),
    icon: '🚀',
    coverKind: 'gradient',
    coverPreset: 'ocean',
  };
  return {
    load: () => Promise.resolve(current),
    save: (input) => {
      current = {
        ...current,
        ...(input.coverPreset ? { coverKind: 'gradient', coverPreset: input.coverPreset } : {}),
        ...(input.coverKind === 'none' ? { coverKind: 'none', coverPreset: null } : {}),
        ...(input.icon !== undefined ? { icon: input.icon } : {}),
      };
      return Promise.resolve(current);
    },
    clear: () => Promise.resolve(),
    uploadCover: () => Promise.resolve(current),
    coverUrl: () => undefined,
    ...overrides,
  };
}

describe('overlay focus restoration and clearance across Dialog, AlertDialog, Sheet, and ConfirmDialog', () => {
  it('restores focus to opener via Safari pointerdown without focus and via ActionMenu withDialogOpener', async () => {
    render(W31bPrimitivesHarness);

    // Safari pointerdown without focusing the opener first (`activeElement === body`).
    const alertBtn = screen.getByTestId('open-direct-alert');
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    expect(document.activeElement).toBe(document.body);
    await fireEvent.pointerDown(alertBtn);
    await fireEvent.click(alertBtn);
    const alertDialog = await screen.findByTestId('direct-alert-content');
    await waitFor(() => {
      expect(alertDialog.contains(document.activeElement)).toBe(true);
    });
    await fireEvent.click(within(alertDialog).getByRole('button', { name: 'Dismiss' }));
    await waitFor(() => {
      expect(screen.queryByTestId('direct-alert-content')).toBeNull();
      expect(document.activeElement).toBe(alertBtn);
    });

    // Opener blurred before sheet opens via pointerdown.
    const sheetBtn = screen.getByTestId('open-direct-sheet');
    alertBtn.blur();
    expect(document.activeElement).toBe(document.body);
    await fireEvent.pointerDown(sheetBtn);
    await fireEvent.click(sheetBtn);
    const sheet = await screen.findByTestId('direct-sheet-content');
    await waitFor(() => {
      expect(sheet.contains(document.activeElement)).toBe(true);
    });
    expect(screen.getByTestId('direct-sheet-title')).toHaveClass('pr-10');
    await fireEvent.click(within(sheet).getByRole('button', { name: 'Close' }));
    await waitFor(() => {
      expect(screen.queryByTestId('direct-sheet-content')).toBeNull();
      expect(document.activeElement).toBe(sheetBtn);
    });

    // AlertDialog and Sheet opened from an ActionMenu line (`withDialogOpener`).
    const menuTrigger = screen.getByTestId('open-overlay-menu');
    menuTrigger.focus();
    await fireEvent.click(menuTrigger);
    await fireEvent.click(await screen.findByRole('menuitem', { name: 'Open alert from menu' }));
    const menuAlert = await screen.findByTestId('direct-alert-content');
    await waitFor(() => {
      expect(menuAlert.contains(document.activeElement)).toBe(true);
    });
    await fireEvent.click(within(menuAlert).getByRole('button', { name: 'Dismiss' }));
    await waitFor(() => {
      expect(screen.queryByTestId('direct-alert-content')).toBeNull();
      expect(document.activeElement).toBe(menuTrigger);
    });

    await fireEvent.click(menuTrigger);
    await fireEvent.click(await screen.findByRole('menuitem', { name: 'Open sheet from menu' }));
    const menuSheet = await screen.findByTestId('direct-sheet-content');
    await waitFor(() => {
      expect(menuSheet.contains(document.activeElement)).toBe(true);
    });
    await fireEvent.click(within(menuSheet).getByRole('button', { name: 'Close' }));
    await waitFor(() => {
      expect(screen.queryByTestId('direct-sheet-content')).toBeNull();
      expect(document.activeElement).toBe(menuTrigger);
    });
  });

  it('applies pr-10 close-button clearance on Dialog.Title and returns focus on close', async () => {
    render(W31bPrimitivesHarness);
    const trigger = screen.getByTestId('open-standard-dialog');
    trigger.focus();
    await fireEvent.click(trigger);

    const dialog = await screen.findByTestId('standard-dialog-content');
    expect(screen.getByTestId('standard-dialog-title')).toHaveClass('pr-10');
    const closeButtons = within(dialog).getAllByRole('button', { name: 'Close' });
    expect(closeButtons.length).toBeGreaterThanOrEqual(1);
    const firstClose = closeButtons[0];
    if (!firstClose) throw new Error('missing close button');
    await fireEvent.click(firstClose);

    await waitFor(() => {
      expect(screen.queryByTestId('standard-dialog-content')).toBeNull();
      expect(document.activeElement).toBe(trigger);
    });
  });

  it('focuses the alertdialog container on open, blocks Escape/dismiss while working, and awaits async onConfirm', async () => {
    let finishAsync: (() => void) | undefined;
    const onConfirm = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          finishAsync = resolve;
        }),
    );
    const view = render(W31bPrimitivesHarness, { props: { onConfirm, confirmWorking: true } });

    // Opening while working=true still places focus on the alertdialog container itself and ignores Escape.
    const trigger = screen.getByTestId('open-confirm');
    trigger.focus();
    await fireEvent.click(trigger);

    const dialog = await screen.findByTestId('confirm-dialog');
    await waitFor(() => {
      expect(document.activeElement).toBe(dialog);
    });
    const cancelBtn = within(dialog).getByRole('button', { name: 'Cancel' });
    const confirmBtn = within(dialog).getByRole('button', { name: 'Delete board' });
    expect(cancelBtn).toBeDisabled();
    expect(confirmBtn).toBeDisabled();
    expect(confirmBtn).toHaveAttribute('aria-busy', 'true');
    await fireEvent.keyDown(dialog, { key: 'Escape' });
    await tick();
    expect(screen.getByTestId('confirm-dialog')).toBeVisible();
    await fireEvent.click(confirmBtn);
    expect(onConfirm).not.toHaveBeenCalled();

    // Release external working flag; async onConfirm keeps the dialog open & Escape-locked until resolved.
    await view.rerender({ onConfirm, confirmWorking: false });
    await fireEvent.click(confirmBtn);
    expect(onConfirm).toHaveBeenCalledOnce();
    await tick();
    expect(screen.getByTestId('confirm-dialog')).toBeVisible();
    expect(confirmBtn).toBeDisabled();
    expect(confirmBtn).toHaveAttribute('aria-busy', 'true');
    await fireEvent.keyDown(dialog, { key: 'Escape' });
    await tick();
    expect(screen.getByTestId('confirm-dialog')).toBeVisible();

    finishAsync?.();
    await waitFor(() => {
      expect(screen.queryByTestId('confirm-dialog')).toBeNull();
      expect(document.activeElement).toBe(trigger);
    });
  });

  it('keeps ConfirmDialog open, clears busy, and emits zero unhandled rejection when async onConfirm rejects', async () => {
    const unhandled: unknown[] = [];
    const onUnhandled = (reason: unknown): void => {
      unhandled.push(reason);
    };
    process.on('unhandledRejection', onUnhandled);
    try {
      let rejectAsync: ((reason?: unknown) => void) | undefined;
      const onConfirm = vi.fn(
        () =>
          new Promise<void>((_resolve, reject) => {
            rejectAsync = reject;
          }),
      );
      render(W31bPrimitivesHarness, { props: { onConfirm } });

      const trigger = screen.getByTestId('open-confirm');
      trigger.focus();
      await fireEvent.click(trigger);

      const dialog = await screen.findByTestId('confirm-dialog');
      const confirmBtn = within(dialog).getByRole('button', { name: 'Delete board' });
      const cancelBtn = within(dialog).getByRole('button', { name: 'Cancel' });

      await fireEvent.click(confirmBtn);
      await tick();
      expect(confirmBtn).toBeDisabled();
      expect(cancelBtn).toBeDisabled();
      expect(confirmBtn).toHaveAttribute('aria-busy', 'true');

      rejectAsync?.(new Error('server refused delete'));
      await waitFor(() => {
        expect(confirmBtn).not.toBeDisabled();
        expect(cancelBtn).not.toBeDisabled();
      });
      expect(confirmBtn).not.toHaveAttribute('aria-busy');
      expect(screen.getByTestId('confirm-dialog')).toBeVisible();

      // After rejection clears busy, Escape closes normally and returns focus to trigger.
      await fireEvent.keyDown(dialog, { key: 'Escape' });
      await waitFor(() => {
        expect(screen.queryByTestId('confirm-dialog')).toBeNull();
        expect(document.activeElement).toBe(trigger);
      });
      expect(unhandled).toEqual([]);
    } finally {
      process.off('unhandledRejection', onUnhandled);
    }
  });
});

describe('PageBannerHeader Escape isolation inside an enclosing Dialog', () => {
  it('closes only the cover picker or icon menu on Escape, restores focus to opener, and scopes aria-busy to file input', async () => {
    let resolveUpload: ((appearance: PageAppearance) => void) | undefined;
    const bannerHost = createBannerHost({
      uploadCover: () =>
        new Promise((resolve) => {
          resolveUpload = resolve;
        }),
    });
    render(W31bPrimitivesHarness, { props: { bannerHost } });

    const openDialog = screen.getByTestId('open-banner-dialog');
    openDialog.focus();
    await fireEvent.click(openDialog);
    const dialog = await screen.findByTestId('banner-enclosing-dialog');
    const changeCover = await within(dialog).findByTestId('banner-change-cover');

    // Open cover picker and focus a preset swatch inside it.
    await fireEvent.click(changeCover);
    const picker = await within(dialog).findByTestId('banner-cover-picker');
    const sunsetSwatch = within(picker).getByTestId('banner-preset-sunset');
    sunsetSwatch.focus();

    // Uploading puts aria-busy on the file input, NOT on its <label>.
    const fileInput = within(picker).getByTestId<HTMLInputElement>('banner-file-input');
    const uploadLabel = within(picker).getByTestId('banner-upload-button');
    const file = new File(['cover'], 'cover.png', { type: 'image/png' });
    Object.defineProperty(fileInput, 'files', { value: [file], configurable: true });
    await fireEvent.change(fileInput);
    await tick();
    expect(fileInput).toHaveAttribute('aria-busy', 'true');
    expect(uploadLabel).not.toHaveAttribute('aria-busy');
    resolveUpload?.(
      defaultAppearance(
        '01930000-0000-7000-8000-00000000a001',
        'block',
        '01930000-0000-7000-8000-00000000a002',
      ),
    );
    await waitFor(() => {
      expect(screen.queryByTestId('banner-cover-picker')).toBeNull();
    });

    // Re-add cover to reopen cover picker and verify Escape with isComposing is ignored.
    await fireEvent.click(await within(dialog).findByTestId('banner-add-cover'));
    const reopenedPicker = await within(dialog).findByTestId('banner-cover-picker');
    const oceanSwatch = within(reopenedPicker).getByTestId('banner-preset-ocean');
    oceanSwatch.focus();
    await fireEvent.keyDown(oceanSwatch, { key: 'Escape', isComposing: true });
    expect(screen.getByTestId('banner-cover-picker')).toBeVisible();
    expect(screen.getByTestId('banner-enclosing-dialog')).toBeVisible();

    // Real Escape closes ONLY the cover picker, keeps the dialog open, and returns focus to banner-change-cover.
    await fireEvent.keyDown(oceanSwatch, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByTestId('banner-cover-picker')).toBeNull();
    });
    expect(screen.getByTestId('banner-enclosing-dialog')).toBeVisible();
    expect(document.activeElement).toBe(within(dialog).getByTestId('banner-change-cover'));

    // Icon menu Escape closes ONLY the icon menu even if focus stayed on the dialog (WebKit click) and restores focus to banner-icon-chip.
    const iconChip = within(dialog).getByTestId('banner-icon-chip');
    await fireEvent.click(iconChip);
    await within(dialog).findByTestId('banner-random-icon');
    dialog.focus();
    await fireEvent.keyDown(dialog, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByTestId('banner-random-icon')).toBeNull();
    });
    expect(screen.getByTestId('banner-enclosing-dialog')).toBeVisible();
    expect(document.activeElement).toBe(iconChip);

    // Next Escape with both menus closed dismisses the enclosing dialog normally.
    await fireEvent.keyDown(iconChip, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByTestId('banner-enclosing-dialog')).toBeNull();
    });
  });

  it('does not hijack Escape from a sibling portaled overlay while the cover picker is open', async () => {
    const inlineBannerHost = createBannerHost();
    render(W31bPrimitivesHarness, { props: { inlineBannerHost } });

    const changeCover = await screen.findByTestId('banner-change-cover');
    await fireEvent.click(changeCover);
    expect(await screen.findByTestId('banner-cover-picker')).toBeVisible();

    // Open a sibling portaled ActionMenu dropdown (non-modal, outside banner root).
    const menuTrigger = screen.getByTestId('open-overlay-menu');
    menuTrigger.focus();
    await fireEvent.click(menuTrigger);
    const menuItem = await screen.findByRole('menuitem', { name: 'Open alert from menu' });
    menuItem.focus();

    // Pressing Escape inside the sibling dropdown closes ONLY the dropdown and leaves the cover picker open.
    await fireEvent.keyDown(menuItem, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByRole('menuitem', { name: 'Open alert from menu' })).toBeNull();
    });
    expect(screen.getByTestId('banner-cover-picker')).toBeVisible();
    expect(document.activeElement).not.toBe(changeCover);
  });
});

describe('ActionMenu sheet keyboard navigation and Tabs single-line discipline', () => {
  it('focuses first enabled sheet item on open, maintains roving tabindex, steps from line tools, and avoids destructive class clash', async () => {
    render(W31bPrimitivesHarness);
    const trigger = screen.getByTestId('open-sheet-menu');
    trigger.focus();
    await fireEvent.click(trigger);

    const sheet = await screen.findByTestId('bottom-sheet');
    // No decorative drag-handle pill in BottomSheet.
    expect(sheet.querySelector('.rounded-full.bg-border')).toBeNull();

    const menu = within(sheet).getByRole('menu', { name: 'Row actions' });
    const renameItem = within(menu).getByRole('menuitem', { name: 'Rename item' });
    const lockedItem = within(menu).getByRole('menuitem', { name: 'Locked action' });
    const deleteItem = within(menu).getByRole('menuitem', { name: 'Delete item' });
    const moveUpTool = within(menu).getByRole('menuitem', { name: 'Move item up' });

    // Initial focus lands directly on the first enabled menu item without manually focusing it.
    await waitFor(() => {
      expect(document.activeElement).toBe(renameItem);
    });
    expect(renameItem).toHaveAttribute('tabindex', '0');
    expect(lockedItem).toHaveAttribute('tabindex', '-1');
    expect(deleteItem).toHaveAttribute('tabindex', '-1');
    // Sheet line-tool buttons remain Tab-reachable (pinned by e2e/view-header.spec.ts).
    expect(moveUpTool).not.toHaveAttribute('tabindex', '-1');

    // Destructive row classes do not clash with muted hover/active classes.
    expect(deleteItem).toHaveClass('text-destructive', 'hover:bg-destructive/10');
    expect(deleteItem).not.toHaveClass('hover:bg-muted');
    expect(deleteItem).not.toHaveClass('active:bg-muted');

    // Dispatch keys directly to document.activeElement from initial focus.
    await fireEvent.keyDown(document.activeElement as HTMLElement, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(deleteItem);
    expect(deleteItem).toHaveAttribute('tabindex', '0');
    expect(renameItem).toHaveAttribute('tabindex', '-1');

    await fireEvent.keyDown(document.activeElement as HTMLElement, { key: 'ArrowUp' });
    expect(document.activeElement).toBe(renameItem);

    await fireEvent.keyDown(document.activeElement as HTMLElement, { key: 'End' });
    expect(document.activeElement).toBe(deleteItem);

    await fireEvent.keyDown(document.activeElement as HTMLElement, { key: 'Home' });
    expect(document.activeElement).toBe(renameItem);

    // Stepping from a focused [data-line-tool] button resolves its row via closest('li') and advances cleanly.
    moveUpTool.focus();
    expect(document.activeElement).toBe(moveUpTool);
    await fireEvent.keyDown(document.activeElement as HTMLElement, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(deleteItem);

    await fireEvent.click(within(sheet).getByRole('button', { name: 'Done' }));
    await waitFor(() => {
      expect(screen.queryByTestId('bottom-sheet')).toBeNull();
      expect(document.activeElement).toBe(trigger);
    });
  });

  it('keeps Tabs.List horizontally scrollable with justify-start and inset focus rings on triggers', () => {
    render(W31bPrimitivesHarness);
    const list = screen.getByTestId('header-tabs');
    expect(list).toHaveClass('overflow-x-auto', 'justify-start', 'max-w-full');
    for (const tab of within(list).getAllByRole('tab')) {
      expect(tab).toHaveClass(
        'whitespace-nowrap',
        'shrink-0',
        'focus-visible:ring-inset',
        'focus-visible:outline-offset-[-2px]',
      );
    }
  });
});

describe('controls, page-chrome primitives, StepUpDialog, and Problems snackbar', () => {
  it('enforces Switch vs Checkbox roles and keeps SubmitButton role="status" mounted without empty:hidden or aria-disabled', async () => {
    const onSubmitForm = vi.fn();
    const view = render(W31bPrimitivesHarness, {
      props: { onSubmitForm, submitWorking: false },
    });

    const toggle = screen.getByRole('switch', { name: 'Instant notifications' });
    expect(toggle).toHaveAttribute('aria-checked', 'false');
    await fireEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-checked', 'true');

    const box = screen.getByRole('checkbox', { name: 'Select all items' });
    expect(box).toHaveAttribute('aria-checked', 'mixed');

    const submitBtn = screen.getByTestId('guarded-submit');
    const liveStatus = submitBtn.parentElement?.querySelector('[role="status"]');
    expect(liveStatus).not.toBeNull();
    expect(liveStatus).not.toHaveClass('empty:hidden');
    expect(liveStatus).toHaveTextContent(/^$/);
    expect(submitBtn).not.toHaveAttribute('aria-disabled');

    await view.rerender({ onSubmitForm, submitWorking: true });
    expect(submitBtn).toBeDisabled();
    expect(submitBtn).toHaveAttribute('aria-busy', 'true');
    expect(submitBtn).not.toHaveAttribute('aria-disabled');
    expect(liveStatus).toHaveTextContent('Saving changes');
    await fireEvent.click(submitBtn);
    expect(onSubmitForm).not.toHaveBeenCalled();
  });

  it('scopes StepUpDialog aria-busy strictly to the active authentication control', async () => {
    vi.stubGlobal('PublicKeyCredential', vi.fn());
    const prevCredentials = Object.getOwnPropertyDescriptor(navigator, 'credentials');
    Object.defineProperty(navigator, 'credentials', { value: {}, configurable: true });
    try {
      const prompt = new StepUpPrompt();
      let finishPassword: (() => void) | undefined;
      render(StepUpDialog, {
        props: {
          prompt,
          ways: () => Promise.resolve({ password: true, passkey: true }),
          onPassword: () =>
            new Promise<void>((resolve) => {
              finishPassword = resolve;
            }),
          onPasskey: () => Promise.resolve(),
          describe: () => 'Wrong password',
        },
      });
      const asking = prompt.ask(false);
      const passkeyBtn = await screen.findByTestId('step-up-passkey');
      const passwordInput = screen.getByTestId('step-up-password');
      const submitBtn = screen.getByTestId('step-up-submit');

      await fireEvent.input(passwordInput, { target: { value: 'secret-pass' } });
      const form = passwordInput.closest('form');
      if (!form) throw new Error('missing step-up form');
      await fireEvent.submit(form);
      await tick();

      expect(submitBtn).toHaveAttribute('aria-busy', 'true');
      expect(passkeyBtn).toBeDisabled();
      expect(passkeyBtn).not.toHaveAttribute('aria-busy');

      finishPassword?.();
      expect(await asking).toBe(true);
      await waitFor(() => {
        expect(screen.queryByTestId('step-up-dialog')).toBeNull();
      });
    } finally {
      if (prevCredentials) Object.defineProperty(navigator, 'credentials', prevCredentials);
      else Reflect.deleteProperty(navigator, 'credentials');
    }
  });

  it('renders PageHeaderBar, EmptyState, PageLoadingSkeleton, ProblemAlert, and FoldHeading with proper a11y semantics', async () => {
    const onOverflow = vi.fn();
    const onRetry = vi.fn();
    const onDismiss = vi.fn();
    const view = render(W31bPrimitivesHarness, {
      props: { onOverflow, onRetry, onDismiss, headerLiveStatus: '' },
    });

    const header = screen.getByTestId('sample-header');
    expect(within(header).getByRole('heading', { level: 1, name: 'Quarterly Plan' })).toBeVisible();
    expect(within(header).getByRole('status')).toHaveTextContent('12 items');
    await fireEvent.click(screen.getByTestId('sample-header-overflow'));
    await fireEvent.click(await screen.findByRole('menuitem', { name: 'Export JSON' }));
    expect(onOverflow).toHaveBeenCalledOnce();

    // Custom titleContent preserves heading semantics, default overflow label is "More", and liveStatus stays mounted.
    const customHeader = screen.getByTestId('custom-header');
    const customHeading = within(customHeader).getByRole('heading', {
      level: 2,
      name: 'Editable Notes',
    });
    expect(customHeading).toContainElement(screen.getByTestId('custom-title-slot'));
    const defaultOverflowBtn = screen.getByTestId('custom-header-overflow');
    expect(defaultOverflowBtn).toHaveAccessibleName('More');
    const persistentStatus = within(customHeader).getByRole('status');
    expect(persistentStatus).toHaveTextContent(/^$/);
    await view.rerender({ onOverflow, onRetry, onDismiss, headerLiveStatus: 'Saved' });
    expect(within(customHeader).getByRole('status')).toBe(persistentStatus);
    expect(persistentStatus).toHaveTextContent('Saved');

    const empty = screen.getByTestId('sample-empty');
    expect(
      within(empty).getByRole('heading', { level: 2, name: 'Nothing scheduled yet' }),
    ).toBeVisible();
    expect(screen.getByTestId('empty-icon').parentElement).toHaveAttribute('aria-hidden', 'true');

    // PageLoadingSkeleton keeps role="status" OUTSIDE [aria-busy="true"].
    const skeleton = screen.getByTestId('sample-skeleton');
    expect(skeleton).not.toHaveAttribute('aria-busy');
    const skeletonStatus = within(skeleton).getByRole('status');
    expect(skeletonStatus).toHaveTextContent('Loading items');
    expect(skeletonStatus.closest('[aria-busy="true"]')).toBeNull();
    const busyRegion = skeleton.querySelector('[aria-busy="true"]');
    expect(busyRegion).not.toBeNull();
    const firstBlock = busyRegion?.querySelector('[data-slot="skeleton"]');
    expect(firstBlock).toHaveAttribute('aria-hidden', 'true');
    expect(firstBlock).toHaveClass('motion-reduce:animate-none');

    const errAlert = screen.getByTestId('sample-problem-error');
    expect(errAlert).toHaveAttribute('role', 'alert');
    await fireEvent.click(screen.getByTestId('sample-problem-error-retry'));
    expect(onRetry).toHaveBeenCalledOnce();
    await fireEvent.click(screen.getByTestId('sample-problem-error-dismiss'));
    expect(onDismiss).toHaveBeenCalledOnce();

    expect(screen.getByTestId('sample-problem-info')).toHaveAttribute('role', 'status');

    const foldBtn = screen.getByTestId('fold-h2');
    expect(foldBtn.closest('h2')).not.toBeNull();
    expect(foldBtn).not.toHaveClass('hover:text-foreground');
    expect(foldBtn).toHaveAttribute('aria-expanded', 'false');
    await fireEvent.click(foldBtn);
    expect(foldBtn).toHaveAttribute('aria-expanded', 'true');
    expect(foldBtn).toHaveAttribute('aria-controls', 'section-body');
  });

  it('tracks Problems hover and focus pause independently and clears focus pause when a toast is dismissed via keyboard', async () => {
    vi.useFakeTimers();
    const { workspace } = setup();
    await workspace.load();
    render(Problems, { workspace });
    workspace.report('load', new BackendError(0));
    await tick();

    const region = screen.getByTestId('problems');
    const dismissBtn = within(region).getByRole('button', { name: 'Dismiss' });

    // Pointer leave while keyboard focus is still inside must keep auto-dismiss paused.
    dismissBtn.focus();
    await fireEvent.focusIn(dismissBtn);
    await fireEvent.pointerEnter(region);
    await fireEvent.pointerLeave(region);
    vi.advanceTimersByTime(10_000);
    await tick();
    expect(region.querySelector('[data-problem="load"]')).not.toBeNull();

    // Moving focus out resumes the timer and dismisses after 8s.
    dismissBtn.blur();
    await fireEvent.focusOut(region, { relatedTarget: document.body });
    vi.advanceTimersByTime(8_000);
    await tick();
    expect(region.querySelector('[data-problem="load"]')).toBeNull();

    // Dismissing the first of two focused toasts hands focus to the second toast's dismiss button.
    workspace.report('load', new BackendError(0));
    workspace.report('save', new BackendError(403));
    await tick();
    const dismissButtons = within(region).getAllByRole('button', { name: 'Dismiss' });
    expect(dismissButtons).toHaveLength(2);
    const [firstDismiss, secondDismiss] = dismissButtons;
    if (!firstDismiss || !secondDismiss) throw new Error('expected two dismiss buttons');
    firstDismiss.focus();
    await fireEvent.focusIn(firstDismiss);
    await fireEvent.click(firstDismiss);
    await tick();
    expect(document.activeElement).toBe(secondDismiss);
    vi.advanceTimersByTime(10_000);
    await tick();
    expect(region.querySelector('[data-problem="save"]')).not.toBeNull();

    // Dismissing the last focused toast must NOT leave focusWithin stuck on the removed node.
    await fireEvent.click(secondDismiss);
    await tick();
    expect(region.querySelector('[data-problem="save"]')).toBeNull();

    // A subsequent toast auto-dismisses normally after 8s.
    workspace.report('export', new BackendError(0));
    await tick();
    expect(region.querySelector('[data-problem="export"]')).not.toBeNull();
    vi.advanceTimersByTime(8_000);
    await tick();
    expect(region.querySelector('[data-problem="export"]')).toBeNull();
  });

  it('keeps roomy Switch/Checkbox hit targets at exact 44px (--spacing-touch) and excludes inline link buttons from 44px min-height', () => {
    const appCss = readFileSync(
      path.resolve(import.meta.dirname, '../../src/styles/app.css'),
      'utf8',
    );
    expect(appCss).toMatch(/--spacing-touch:\s*2\.75rem;/);

    const comfortableRule =
      /\[data-density='comfortable'\]\s*:is\(\[data-slot='switch'\],\s*\[data-slot='checkbox'\]\)::after\s*\{([^}]+)\}/.exec(
        appCss,
      );
    const coarseRule =
      /@media\s*\(pointer:\s*coarse\)\s*\{\s*:root:not\(\[data-density\]\)\s*:is\(\[data-slot='switch'\],\s*\[data-slot='checkbox'\]\)::after\s*\{([^}]+)\}/.exec(
        appCss,
      );
    expect(comfortableRule?.[1]?.trim()).toBe(
      'inset: min(0px, (100% - var(--spacing-touch)) / 2);',
    );
    expect(coarseRule?.[1]?.trim()).toBe('inset: min(0px, (100% - var(--spacing-touch)) / 2);');

    // Inline prose link buttons must not inflate line boxes to 44px; standard buttons keep roomy touch height.
    render(W31bPrimitivesHarness);
    expect(screen.getByTestId('inline-link-btn')).not.toHaveClass('roomy:min-h-touch');
    expect(screen.getByTestId('header-primary')).toHaveClass('roomy:min-h-touch');
    expect(screen.getByTestId('header-quiet')).toHaveClass('roomy:min-h-touch');
  });
});
