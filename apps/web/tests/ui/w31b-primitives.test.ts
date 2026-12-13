/**
 * Behavioral tests for Wave 31B-1 UI primitives, overlays, and shared page-chrome components:
 * - Triggerless focus return on `AlertDialog`, `Sheet`, and `Dialog`
 * - `Dialog.Title` / `Sheet.Title` `pr-10` close-button clearance
 * - `ConfirmDialog` safe initial focus on Cancel and `working` lock
 * - `ActionMenu` roving arrow/Home/End keyboard navigation in `BottomSheet` mode
 * - `Tabs` single-line no-wrap horizontal scroll discipline
 * - `SubmitButton` double-submit lock and `role="status"` working announcement
 * - `Switch` vs `Checkbox` ARIA role semantics
 * - `PageHeaderBar`, `EmptyState`, `PageLoadingSkeleton`, `ProblemAlert`, `FoldHeading`
 * - `Problems` snackbar auto-dismiss pause on hover/focus
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import Problems from '../../src/app/Problems.svelte';
import { BackendError } from '$lib/state/backend.ts';

import { setup } from '../state/support.ts';
import W31bPrimitivesHarness from './W31bPrimitivesHarness.svelte';

afterEach(() => {
  vi.useRealTimers();
  cleanup();
});

describe('overlay focus restoration and clearance across Dialog, AlertDialog, Sheet, and ConfirmDialog', () => {
  it('restores focus to opener when triggerless AlertDialog and Sheet close', async () => {
    render(W31bPrimitivesHarness);

    const alertBtn = screen.getByTestId('open-direct-alert');
    alertBtn.focus();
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

    const sheetBtn = screen.getByTestId('open-direct-sheet');
    sheetBtn.focus();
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

  it('starts focus on Cancel in ConfirmDialog and blocks double-confirm while working', async () => {
    const onConfirm = vi.fn();
    const view = render(W31bPrimitivesHarness, { props: { onConfirm, confirmWorking: false } });

    const trigger = screen.getByTestId('open-confirm');
    trigger.focus();
    await fireEvent.click(trigger);

    const dialog = await screen.findByTestId('confirm-dialog');
    const cancelBtn = within(dialog).getByRole('button', { name: 'Cancel' });
    await waitFor(() => {
      expect(document.activeElement).toBe(cancelBtn);
    });

    await view.rerender({ onConfirm, confirmWorking: true });
    const confirmBtn = within(dialog).getByRole('button', { name: 'Delete board' });
    expect(confirmBtn).toBeDisabled();
    expect(confirmBtn).toHaveAttribute('aria-busy', 'true');
    await fireEvent.click(confirmBtn);
    expect(onConfirm).not.toHaveBeenCalled();

    await view.rerender({ onConfirm, confirmWorking: false });
    await fireEvent.click(cancelBtn);
    await waitFor(() => {
      expect(screen.queryByTestId('confirm-dialog')).toBeNull();
      expect(document.activeElement).toBe(trigger);
    });
  });
});

describe('ActionMenu sheet keyboard navigation and Tabs single-line discipline', () => {
  it('navigates enabled sheet menu items with ArrowDown, ArrowUp, Home, and End and skips disabled items', async () => {
    render(W31bPrimitivesHarness);
    const trigger = screen.getByTestId('open-sheet-menu');
    trigger.focus();
    await fireEvent.click(trigger);

    const sheet = await screen.findByTestId('bottom-sheet');
    const menu = within(sheet).getByRole('menu', { name: 'Row actions' });
    const renameItem = within(menu).getByRole('menuitem', { name: 'Rename item' });
    const deleteItem = within(menu).getByRole('menuitem', { name: 'Delete item' });

    renameItem.focus();
    await fireEvent.keyDown(menu, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(deleteItem);

    await fireEvent.keyDown(menu, { key: 'ArrowUp' });
    expect(document.activeElement).toBe(renameItem);

    await fireEvent.keyDown(menu, { key: 'End' });
    expect(document.activeElement).toBe(deleteItem);

    await fireEvent.keyDown(menu, { key: 'Home' });
    expect(document.activeElement).toBe(renameItem);

    await fireEvent.click(within(sheet).getByRole('button', { name: 'Done' }));
    await waitFor(() => {
      expect(screen.queryByTestId('bottom-sheet')).toBeNull();
      expect(document.activeElement).toBe(trigger);
    });
  });

  it('keeps Tabs.List horizontally scrollable with justify-start and single-line triggers', () => {
    render(W31bPrimitivesHarness);
    const list = screen.getByTestId('header-tabs');
    expect(list).toHaveClass('overflow-x-auto', 'justify-start', 'max-w-full');
    for (const tab of within(list).getAllByRole('tab')) {
      expect(tab).toHaveClass('whitespace-nowrap', 'shrink-0');
    }
  });
});

describe('controls, page-chrome primitives, and snackbar hover pause', () => {
  it('enforces Switch vs Checkbox ARIA roles and SubmitButton double-submit lock', async () => {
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
    await view.rerender({ onSubmitForm, submitWorking: true });
    expect(submitBtn).toBeDisabled();
    expect(submitBtn).toHaveAttribute('aria-busy', 'true');
    expect(submitBtn).toHaveAttribute('aria-disabled', 'true');
    expect(screen.getByText('Saving changes')).toHaveAttribute('role', 'status');
    await fireEvent.click(submitBtn);
    expect(onSubmitForm).not.toHaveBeenCalled();
  });

  it('renders PageHeaderBar, EmptyState, PageLoadingSkeleton, ProblemAlert, and FoldHeading cleanly', async () => {
    const onOverflow = vi.fn();
    const onRetry = vi.fn();
    const onDismiss = vi.fn();
    render(W31bPrimitivesHarness, { props: { onOverflow, onRetry, onDismiss } });

    const header = screen.getByTestId('sample-header');
    expect(within(header).getByRole('heading', { level: 1, name: 'Quarterly Plan' })).toBeVisible();
    expect(within(header).getByRole('status')).toHaveTextContent('12 items');
    await fireEvent.click(screen.getByTestId('sample-header-overflow'));
    await fireEvent.click(await screen.findByRole('menuitem', { name: 'Export JSON' }));
    expect(onOverflow).toHaveBeenCalledOnce();

    const empty = screen.getByTestId('sample-empty');
    expect(
      within(empty).getByRole('heading', { level: 2, name: 'Nothing scheduled yet' }),
    ).toBeVisible();
    expect(screen.getByTestId('empty-icon').parentElement).toHaveAttribute('aria-hidden', 'true');

    const skeleton = screen.getByTestId('sample-skeleton');
    expect(skeleton).toHaveAttribute('aria-busy', 'true');
    expect(within(skeleton).getByRole('status')).toHaveTextContent('Loading items');
    const firstBlock = skeleton.querySelector('[data-slot="skeleton"]');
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
    expect(foldBtn).toHaveAttribute('aria-expanded', 'false');
    await fireEvent.click(foldBtn);
    expect(foldBtn).toHaveAttribute('aria-expanded', 'true');
    expect(foldBtn).toHaveAttribute('aria-controls', 'section-body');
  });

  it('pauses Problems snackbar auto-dismiss while hovered and dismisses after pointer leaves', async () => {
    vi.useFakeTimers();
    const { workspace } = setup();
    await workspace.load();
    render(Problems, { workspace });
    workspace.report('load', new BackendError(0));
    await tick();

    const region = screen.getByTestId('problems');
    expect(region.querySelector('[data-problem="load"]')).not.toBeNull();

    await fireEvent.pointerEnter(region);
    vi.advanceTimersByTime(10_000);
    await tick();
    expect(region.querySelector('[data-problem="load"]')).not.toBeNull();

    await fireEvent.pointerLeave(region);
    vi.advanceTimersByTime(8_000);
    await tick();
    expect(region.querySelector('[data-problem="load"]')).toBeNull();
  });
});
