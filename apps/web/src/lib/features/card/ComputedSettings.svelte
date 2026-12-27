<!--
  What a property computes, or where its due days end, as the second page of
  its menu (`PropertyMenu`): loaded as its own chunk the first time.

  - A formula is written and tried on the board in `FormulaBuilder`.
  - A rollup chooses what it gathers, and what that comes to, in
    `RollupSettingsForm`.
  - A date property chooses the zone its whole days end in as deadlines:
    the reader's, UTC, or Anywhere on Earth (UTC-12). Stored at once.

  Each is stored here, and what the server refuses is said above it, where it
  is seen however much is below.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { DeadlineTzMode, PropertyTemplate, RollupSettings } from '$lib/logic/wire.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import { reasonLine } from '$lib/state/problem-line.ts';

  import FormulaBuilder from './FormulaBuilder.svelte';
  import { setPropertySettings } from './property-actions.ts';
  import RollupSettingsForm from './RollupSettingsForm.svelte';

  interface Props {
    board: BoardStore;
    template: PropertyTemplate;
    onDone: () => void;
  }

  let { board, template, onDone }: Props = $props();

  const MODES: { value: DeadlineTzMode; label: () => string }[] = [
    { value: 'local', label: m.deadline_mode_local },
    { value: 'utc', label: m.deadline_mode_utc },
    { value: 'aoe', label: m.deadline_mode_aoe },
  ];

  let saving = $state(false);
  let saveError = $state('');

  async function saveSettings(
    settings: Pick<PropertyTemplate, 'formula' | 'rollup' | 'deadlineTzMode'>,
  ): Promise<void> {
    if (saving) return;
    saving = true;
    saveError = '';
    try {
      const result = await setPropertySettings(board, template.id, settings);
      if (result.ok) {
        onDone();
      } else {
        saveError = reasonLine(result.error) ?? m.app_problem_save();
      }
    } catch (error) {
      saveError = reasonLine(error) ?? m.app_problem_save();
    } finally {
      saving = false;
    }
  }

  function edited(): void {
    saveError = '';
  }
</script>

<div class="flex flex-col gap-2 p-1" data-testid="computed-settings">
  <p class="text-sm text-destructive empty:hidden" role="alert" data-testid="computed-save-error">
    {saveError}
  </p>
  {#if template.type === 'formula'}
    <FormulaBuilder
      {board}
      {template}
      {saving}
      onEdit={edited}
      onSave={(formula: string | undefined) => void saveSettings({ formula })}
    />
  {:else if template.type === 'rollup'}
    <RollupSettingsForm
      {board}
      {template}
      {saving}
      onEdit={edited}
      onSave={(rollup: RollupSettings) => void saveSettings({ rollup })}
    />
  {:else if template.type === 'date'}
    <div role="radiogroup" aria-label={m.property_settings_deadline()} class="flex flex-col">
      {#each MODES as mode (mode.value)}
        <label class="flex min-h-8 items-center gap-2 rounded-sm px-2 py-1 hover:bg-muted">
          <input
            type="radio"
            name="deadline-mode"
            value={mode.value}
            checked={(template.deadlineTzMode ?? 'local') === mode.value}
            disabled={saving}
            data-testid="deadline-mode-{mode.value}"
            onchange={() => {
              void saveSettings({ deadlineTzMode: mode.value });
            }}
          />
          <span class="min-w-0 flex-1 truncate">{mode.label()}</span>
        </label>
      {/each}
    </div>
  {/if}
</div>
