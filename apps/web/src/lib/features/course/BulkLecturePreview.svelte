<!--
  The chapters and lectures about to be added, each to be put right before it is
  made: its title, how much study it is, or left out. A lecture stands under the
  chapter above it.
-->
<script lang="ts">
  import { tick } from 'svelte';

  import XIcon from '@lucide/svelte/icons/x';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    AMOUNT_UNITS,
    isValidUnitAmount,
    UNIT_AMOUNT_MAX,
    UNIT_AMOUNT_MIN,
    type AmountUnit,
  } from '$lib/logic/course-schedule.ts';
  import type { SyllabusItem } from '$lib/logic/lecture-syllabus.ts';
  import { Input } from '$lib/ui/input/index.js';

  import { amountUnitLabel } from './course-schedule-labels.ts';

  interface Props {
    items: readonly SyllabusItem[];
    disabled: boolean;
    onChange: (item: SyllabusItem) => void;
    onRemove: (key: number) => void;
  }

  let { items, disabled, onChange, onRemove }: Props = $props();

  let list = $state<HTMLElement>();

  /** Takes the item out, the focus on what stands in its place. */
  async function remove(key: number, at: number): Promise<void> {
    onRemove(key);
    await tick();
    const buttons = list?.querySelectorAll<HTMLElement>('[data-testid="bulk-item-remove"]');
    (buttons?.[at] ?? buttons?.[at - 1])?.focus();
  }
</script>

<ol bind:this={list} class="flex flex-col gap-2" data-testid="bulk-preview">
  {#each items as item, at (item.key)}
    {@const number = at + 1}
    <li
      class={[
        'flex flex-wrap items-center gap-2 rounded-lg border p-2',
        item.kind === 'chapter' && 'bg-muted/40',
      ]}
      data-kind={item.kind}
      data-testid="bulk-item"
    >
      {#if item.kind === 'chapter'}
        <span class="text-xs font-medium text-muted-foreground">
          {m.course_bulk_kind_chapter()}
        </span>
      {/if}
      <Input
        class={[
          'min-w-0 roomy:min-h-touch',
          item.kind === 'chapter' ? 'w-auto flex-1' : 'basis-full sm:flex-1',
        ]}
        aria-label={m.course_bulk_item_title({ number })}
        aria-invalid={item.title.trim() === '' ? 'true' : undefined}
        data-testid="bulk-item-title"
        {disabled}
        bind:value={
          () => item.title,
          (title: string) => {
            onChange({ ...item, title });
          }
        }
      />
      {#if item.kind === 'unit'}
        <Input
          type="number"
          inputmode="numeric"
          min={UNIT_AMOUNT_MIN}
          max={UNIT_AMOUNT_MAX}
          class="w-24 tabular-nums roomy:min-h-touch"
          aria-label={m.course_bulk_item_amount({ number })}
          aria-invalid={item.amount !== null && !isValidUnitAmount(item.amount)
            ? 'true'
            : undefined}
          data-testid="bulk-item-amount"
          {disabled}
          bind:value={
            () => item.amount,
            (amount: number | null) => {
              const amountUnit = item.amountUnit ?? (amount === null ? null : 'minutes');
              onChange({ ...item, amount, amountUnit });
            }
          }
        />
        <select
          class="h-7 max-w-full min-w-0 rounded-lg border border-input-border bg-transparent pr-8 pl-2.5 text-base text-foreground outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
          aria-label={m.course_bulk_item_unit({ number })}
          data-testid="bulk-item-unit"
          {disabled}
          bind:value={
            () => item.amountUnit ?? 'minutes',
            (amountUnit: AmountUnit) => {
              onChange({ ...item, amountUnit });
            }
          }
        >
          {#each AMOUNT_UNITS as unit (unit)}
            <option value={unit}>{amountUnitLabel(unit)}</option>
          {/each}
        </select>
      {/if}
      <IconButton
        type="button"
        label={m.course_bulk_item_remove({ number })}
        data-testid="bulk-item-remove"
        {disabled}
        onclick={() => void remove(item.key, at)}
      >
        <XIcon />
      </IconButton>
    </li>
  {/each}
</ol>
