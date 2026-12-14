<!--
  Tells the reader what went wrong: a change that was refused and taken back,
  a reading or an archive that failed; and the saves the server did not read,
  kept where they were written, once they are no longer sent by themselves
  (`KeptSaves.told`), with "Save again". One line each, in a live region, until
  dismissed or a while has passed. A file that did not upload is told where
  its upload is shown (features/shell/Transfers.svelte), not here.
-->
<script lang="ts">
  import CircleAlertIcon from '@lucide/svelte/icons/circle-alert';
  import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
  import XIcon from '@lucide/svelte/icons/x';
  import { tick } from 'svelte';

  import { reloadForNewVersion, staleBuild } from '$lib/chunk-reload.svelte.ts';
  import { nameOfWorkspace } from '$lib/components/workspace-name.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { humanFileSize } from '$lib/logic/format.ts';
  import { reasonLine } from '$lib/state/problem-line.ts';
  import { largeSaveRefused } from '$lib/state/refusal-lines.ts';
  import type { Problem, Workspace } from '$lib/state/workspace.svelte.ts';

  let { workspace }: { workspace: Workspace } = $props();

  const workspaceName = $derived(nameOfWorkspace(workspace.info, m.shell_workspace_unnamed));

  /** How long a line stays when nobody dismisses it, in milliseconds. */
  const STAY = 8000;

  function text(problem: Problem): string {
    const error = problem.error;
    // No answer at all.
    if (error?.status === 0) return m.app_problem_network();
    // More than the organization's plan stores, not a permission (403 `plan_limit`).
    if (error?.reason === 'plan_limit') return m.app_problem_plan_limit();
    // A large body the server did not read for room or pace, sent again for a
    // while first (`large-bodies.ts`): the change is still where it was written,
    // and the reader is told so, not why the server had no room.
    const large = largeSaveRefused(error);
    if (large !== undefined) return large;
    if (error?.status === 507 || error?.reason === 'storage_full') {
      return m.app_problem_storage_full();
    }
    // The limits of a wiki's tree, which nothing in the request could have helped.
    if (error?.reason === 'page_too_deep' && error.limit) {
      return m.app_problem_page_too_deep({ limit: error.limit });
    }
    if (error?.reason === 'card_too_deep') {
      return m.app_problem_card_too_deep({ limit: error.limit ?? 3 });
    }
    if (error?.reason === 'too_many_pages' && error.limit) {
      return m.app_problem_too_many_pages({ limit: error.limit });
    }
    if (error?.reason === 'too_many_cards' && error.limit) {
      return m.app_problem_too_many_cards({ limit: error.limit });
    }
    if (error?.reason === 'too_many_units' && error.limit) {
      return m.app_problem_too_many_units({ limit: error.limit });
    }
    if (error?.reason === 'too_many_favorites' && error.limit) {
      return m.app_problem_too_many_favorites({ limit: error.limit });
    }
    // A diary's day holds one entry: one from the trash finds it taken.
    if (error?.reason === 'day_taken') return m.app_problem_day_taken();
    if (error?.reason === 'too_many_chapters' && error.limit) {
      return m.app_problem_too_many_chapters({ limit: error.limit });
    }
    if (problem.action === 'import' && error?.reason === 'archive_too_large' && error.limit) {
      return m.app_problem_import_too_large({ limit: humanFileSize(error.limit) });
    }
    // Refused only once the server had no room for a while (`api/import-room.ts`).
    if (problem.action === 'import' && error?.reason === 'server_imports_busy') {
      return m.import_problem_server_busy();
    }
    if (problem.action === 'import' && error?.reason === 'import_running') {
      return m.import_problem_busy();
    }
    if (problem.action === 'import' && error?.reason === 'too_many_uploads') {
      return m.app_problem_upload_busy();
    }
    const byReason = reasonLine(error);
    if (byReason) return byReason;
    if (problem.action === 'import' && error?.status === 403) {
      return m.app_problem_import_forbidden({ workspace: workspaceName });
    }
    if (error?.status === 403) return m.app_problem_forbidden();
    if (problem.action === 'import' && error?.status === 413) {
      return m.app_problem_import_too_big();
    }
    if (problem.action === 'import' && error?.status === 400) {
      return m.app_problem_import_invalid();
    }
    if (problem.action === 'import' && error?.status === 429) {
      return m.problem_not_now();
    }
    switch (problem.action) {
      // Answered 404: a page somebody else deleted meanwhile, taken off the tree.
      case 'movePage':
        return m.app_problem_page_move_gone();
      case 'moveUnit':
        return m.app_problem_unit_move_gone();
      case 'export':
        return m.app_problem_export();
      case 'import':
        return m.app_problem_import();
      case 'load':
        return m.app_problem_load();
      case 'undo':
        return m.app_problem_undo();
      default:
        return m.app_problem_save();
    }
  }

  /** Pause auto-dismiss while pointer or keyboard focus is independently inside the snackbar stack. */
  let container = $state<HTMLDivElement | null>(null);
  let hovered = $state(false);
  let focusWithin = $state(false);
  const paused = $derived(hovered || focusWithin);

  function syncFocusWithin(): void {
    const active = document.activeElement;
    focusWithin = active instanceof Node && (container?.contains(active) ?? false);
  }

  async function dismissToast(remove: () => void, button: HTMLButtonElement): Promise<void> {
    const hadFocus = document.activeElement === button;
    const buttons = [
      ...(container?.querySelectorAll<HTMLButtonElement>('button[data-problem-dismiss]') ?? []),
    ];
    const index = buttons.indexOf(button);
    const nextButton = index >= 0 ? (buttons[index + 1] ?? buttons[index - 1]) : undefined;
    remove();
    if (hadFocus && nextButton?.isConnected) {
      nextButton.focus({ preventScroll: true });
    }
    await tick();
    syncFocusWithin();
  }

  $effect(() => {
    if (paused) return;
    const timers = workspace.problems.map((problem) =>
      setTimeout(() => {
        workspace.dismissProblem(problem.id);
      }, STAY),
    );
    return () => {
      for (const timer of timers) clearTimeout(timer);
    };
  });

  /** The line of the saves kept unsaved and no longer sent by themselves (`KeptSaves.told`). */
  const keptLine = $derived.by(() => {
    const told = workspace.keptSaves.told;
    return told === undefined
      ? undefined
      : (largeSaveRefused(told) ?? m.app_problem_large_bodies_busy());
  });

  const visibleCount = $derived(
    workspace.problems.length + (keptLine !== undefined ? 1 : 0) + (staleBuild.detected ? 1 : 0),
  );

  $effect(() => {
    if (visibleCount === 0) hovered = false;
    syncFocusWithin();
  });
</script>

<div
  bind:this={container}
  class="pointer-events-none fixed inset-x-0 bottom-[calc(var(--safe-bottom)+var(--keyboard)+0.75rem)] z-[60] flex flex-col items-center gap-2 pr-[calc(var(--safe-right)+0.75rem)] pl-[calc(var(--safe-left)+0.75rem)]"
  role="status"
  aria-live="polite"
  data-testid="problems"
  data-print-hide
  onpointerenter={() => {
    hovered = true;
  }}
  onpointerleave={() => {
    hovered = false;
  }}
  onfocusin={() => {
    focusWithin = true;
  }}
  onfocusout={(event) => {
    const next = event.relatedTarget;
    if (!(next instanceof Node) || !event.currentTarget.contains(next)) focusWithin = false;
  }}
>
  {#if staleBuild.detected}
    <button
      type="button"
      class="pointer-events-auto flex max-w-md items-center gap-2 rounded-lg border border-border bg-popover px-3 py-2 text-left text-sm font-medium text-popover-foreground shadow-sm outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50 roomy:min-h-touch"
      data-testid="new-version-banner"
      onclick={() => void reloadForNewVersion()}
    >
      <RefreshCwIcon class="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
      <span>{m['BoardPage.newVersion']()}</span>
    </button>
  {/if}
  {#if keptLine !== undefined}
    <!-- It stays until dismissed: what is kept keeps its mark, with "Save again", where it was written. -->
    <div
      class="pointer-events-auto flex max-w-md items-center gap-2 rounded-lg border border-border bg-popover py-2 pr-2 pl-3 text-popover-foreground shadow-sm"
      data-problem="kept"
    >
      <CircleAlertIcon class="size-4 shrink-0 text-destructive" aria-hidden="true" />
      <p class="min-w-0 flex-1">{keptLine}</p>
      <button
        type="button"
        class="shrink-0 rounded-md px-2 py-1 text-sm font-medium outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50 roomy:min-h-touch"
        data-testid="save-again"
        onclick={() => void workspace.keptSaves.saveAgain()}
      >
        {m.app_problem_save_again()}
      </button>
      <button
        type="button"
        class="grid size-8 shrink-0 place-items-center rounded-md outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50 roomy:size-touch"
        aria-label={m.app_problem_dismiss()}
        data-problem-dismiss
        onclick={(event) => {
          void dismissToast(() => {
            workspace.keptSaves.dismiss();
          }, event.currentTarget);
        }}
      >
        <XIcon class="size-4" aria-hidden="true" />
      </button>
    </div>
  {/if}
  {#each workspace.problems as problem (problem.id)}
    <div
      class="pointer-events-auto flex max-w-md items-center gap-2 rounded-lg border border-border bg-popover py-2 pr-2 pl-3 text-popover-foreground shadow-sm"
      data-problem={problem.action}
    >
      <CircleAlertIcon class="size-4 shrink-0 text-destructive" aria-hidden="true" />
      <p class="min-w-0 flex-1">{text(problem)}</p>
      <button
        type="button"
        class="grid size-8 shrink-0 place-items-center rounded-md outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50 roomy:size-touch"
        aria-label={m.app_problem_dismiss()}
        data-problem-dismiss
        onclick={(event) => {
          void dismissToast(() => {
            workspace.dismissProblem(problem.id);
          }, event.currentTarget);
        }}
      >
        <XIcon class="size-4" aria-hidden="true" />
      </button>
    </div>
  {/each}
</div>
