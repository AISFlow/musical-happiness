<!--
  A new goal, or the goal on the page changed: its title, period, dates, the
  goal it is aligned under (one of the top level, never itself, and none for a
  goal that has goals under it), and what it is about.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { GOALS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import type { CreateGoalRequest, Goal, GoalView } from '$lib/state/goal-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';

  interface Props {
    open: boolean;
    /** The goal changed; none for a new one. */
    goal?: Goal | undefined;
    /** Whether `goal` has goals aligned under it, which keeps it at the top. */
    hasChildren?: boolean;
    /** The workspace's goals, of which active top-level ones (and the current parent) may be a parent. */
    goals: readonly GoalView[];
    /** A period to start a new goal in: the one the list shows. */
    period?: string | undefined;
    saving: boolean;
    /** Saves the goal; whether it was saved. */
    onSave: (request: CreateGoalRequest) => Promise<boolean>;
  }

  let {
    open = $bindable(),
    goal,
    hasChildren = false,
    goals,
    period,
    saving,
    onSave,
  }: Props = $props();

  const uid = $props.id();
  let title = $state('');
  let periodLabel = $state('');
  let startDate = $state('');
  let dueDate = $state('');
  let parentGoalId = $state('');
  let description = $state('');
  let failed = $state(false);
  let snapshotKey = '';

  // Snapshot the target goal once when the dialog opens so failed saves or refreshes keep user edits.
  $effect(() => {
    const key = open ? (goal?.id ?? 'new') : '';
    if (key === snapshotKey) return;
    snapshotKey = key;
    if (!open) return;
    untrack(() => {
      title = goal?.title ?? '';
      periodLabel = goal?.periodLabel ?? period ?? '';
      startDate = goal?.startDate ?? '';
      dueDate = goal?.dueDate ?? '';
      parentGoalId = goal?.parentGoalId ?? '';
      description = goal?.description ?? '';
      failed = false;
    });
  });

  closeOnBack(
    () => open,
    () => {
      open = false;
    },
  );

  const parents = $derived(
    goals.filter(
      (view) =>
        view.goal.parentGoalId === null &&
        view.goal.id !== goal?.id &&
        (view.goal.archivedAt === null || view.goal.id === goal?.parentGoalId),
    ),
  );

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    failed = false;
    const saved = await onSave({
      title: title.trim(),
      periodLabel: periodLabel.trim(),
      startDate: startDate || null,
      dueDate: dueDate || null,
      parentGoalId: parentGoalId || null,
      description,
    });
    if (saved) open = false;
    else failed = true;
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content
    class="max-h-[calc(100dvh-2rem-var(--safe-top)-var(--safe-bottom)-var(--keyboard))] max-w-xl overflow-y-auto"
    data-testid="goal-form"
  >
    <Dialog.Header>
      <Dialog.Title>{goal ? m.goals_form_edit() : m.goals_new()}</Dialog.Title>
    </Dialog.Header>
    <form class="form" onsubmit={submit}>
      <label>
        <span>{m.goals_field_title()}</span>
        <input
          required
          maxlength={GOALS.titleMaxChars}
          bind:value={title}
          data-testid="goal-form-title"
        />
      </label>
      <label>
        <span>{m.goals_field_period()}</span>
        <input
          maxlength={GOALS.periodLabelMaxChars}
          bind:value={periodLabel}
          placeholder="2026 Q4"
        />
      </label>
      <div class="pair">
        <label>
          <span>{m.goals_field_start()}</span>
          <input type="date" bind:value={startDate} />
        </label>
        <label>
          <span>{m.goals_field_due()}</span>
          <input type="date" bind:value={dueDate} />
        </label>
      </div>
      <label>
        <span>{m.goals_field_parent()}</span>
        <select
          bind:value={parentGoalId}
          disabled={hasChildren}
          aria-describedby={hasChildren ? `${uid}-parent` : undefined}
        >
          <option value="">{m.goals_parent_none()}</option>
          {#each parents as view (view.goal.id)}
            <option value={view.goal.id}>{view.goal.title}</option>
          {/each}
        </select>
        {#if hasChildren}
          <small id="{uid}-parent">{m.goals_parent_has_children()}</small>
        {/if}
      </label>
      <label>
        <span>{m.goals_field_description()}</span>
        <textarea rows="3" maxlength={GOALS.descriptionMaxChars} bind:value={description}
        ></textarea>
      </label>
      {#if failed}
        <p class="failed" role="alert">{m.goals_error_save()}</p>
      {/if}
      <div class="actions">
        <Button
          type="button"
          variant="outline"
          class="roomy:min-h-touch"
          onclick={() => {
            open = false;
          }}
        >
          {m.goals_cancel()}
        </Button>
        <Button
          type="submit"
          class="roomy:min-h-touch"
          disabled={saving || !title.trim()}
          data-testid="goal-form-save"
        >
          {m.goals_save()}
        </Button>
      </div>
    </form>
  </Dialog.Content>
</Dialog.Root>

<style>
  .form {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.875rem;
  }
  label {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.375rem;
    font-size: 0.875rem;
    font-weight: 500;
  }
  input,
  select,
  textarea {
    width: 100%;
    min-width: 0;
    min-height: 2.75rem;
    padding: 0 0.625rem;
    border: 1px solid var(--input-border);
    border-radius: var(--radius);
    background: var(--background);
    font-size: var(--text-base);
    font-weight: 400;
  }
  @media (pointer: fine) and (min-width: 48rem) {
    input,
    select,
    textarea {
      font-size: var(--text-sm);
    }
  }
  textarea {
    padding: 0.5rem 0.625rem;
    resize: vertical;
  }
  small {
    font-weight: 400;
    color: var(--muted-foreground);
  }
  .pair {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(10rem, 100%), 1fr));
    gap: 0.875rem;
  }
  .failed {
    margin: 0;
    font-size: 0.875rem;
    color: var(--destructive);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 0.5rem;
  }
</style>
