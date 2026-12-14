<!--
  A board's rules: due date property, rule of done, and optional unique card ID
  prefix (`LAB` -> `LAB-1`). Shown in the view's properties panel (all three)
  and under a card's recurrence picker (due date & done rule).
-->
<script lang="ts">
  import XIcon from '@lucide/svelte/icons/x';
  import { untrack } from 'svelte';

  import { CARDS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isComposing } from '$lib/keys.ts';
  import { isValidCardIdPrefix, normalizeCardIdPrefix } from '$lib/logic/card-numbers.ts';
  import { doneChoices as doneChoicesOf, doneChoiceValue } from '$lib/logic/done-rule.ts';
  import type { DoneRule, PropertyTemplate } from '$lib/logic/wire.ts';

  interface Props {
    /** The board's card properties. */
    properties: readonly PropertyTemplate[];
    /** The date property it names as its due date; none falls back to its first. */
    dueDatePropertyId: string | null | undefined;
    doneWhen: DoneRule | null | undefined;
    /** Optional project unique card ID prefix (e.g. `LAB`, `DEV`). */
    cardIdPrefix?: string | null | undefined;
    onDueProperty: (propertyId: string | undefined) => void;
    onDoneRule: (rule: DoneRule | undefined) => void;
    onCardIdPrefix?: (prefix: string | undefined) => void;
  }

  let {
    properties,
    dueDatePropertyId,
    doneWhen,
    cardIdPrefix,
    onDueProperty,
    onDoneRule,
    onCardIdPrefix,
  }: Props = $props();

  const dateProperties = $derived(properties.filter((prop) => prop.type === 'date'));
  const doneChoices = $derived(doneChoicesOf(properties));
  const selectedDoneValue = $derived(doneChoiceValue(doneWhen));
  const showRules = $derived(
    dateProperties.length > 0 || doneChoices.length > 0 || onCardIdPrefix !== undefined,
  );

  let prefixDraft = $state(untrack(() => cardIdPrefix ?? ''));
  let editingPrefix = $state(false);
  $effect(() => {
    const stored = cardIdPrefix ?? '';
    if (!untrack(() => editingPrefix)) prefixDraft = stored;
  });

  const normalizedDraft = $derived(normalizeCardIdPrefix(prefixDraft));
  const prefixInvalid = $derived(normalizedDraft !== '' && !isValidCardIdPrefix(normalizedDraft));

  function commitPrefix(): void {
    editingPrefix = false;
    const stored = cardIdPrefix ?? '';
    if (normalizedDraft === '') {
      if (stored !== '') onCardIdPrefix?.(undefined);
      prefixDraft = '';
      return;
    }
    if (!isValidCardIdPrefix(normalizedDraft)) return;
    prefixDraft = normalizedDraft;
    if (normalizedDraft !== stored) onCardIdPrefix?.(normalizedDraft);
  }

  const selectClass =
    'h-8 w-full max-w-full min-w-0 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base text-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none dark:bg-input/30 fine:md:text-sm group-data-[presentation=sheet]/surface:h-touch';
</script>

{#if showRules}
  <div class="grid gap-2 border-t p-2 text-xs" data-testid="board-today-rules">
    {#if dateProperties.length > 0}
      <label class="grid min-w-0 gap-1">
        <span class="font-medium text-muted-foreground">{m.view_due_date_property()}</span>
        <select
          class={selectClass}
          data-testid="board-due-date-property"
          value={dueDatePropertyId ?? ''}
          onchange={(e) => {
            onDueProperty(e.currentTarget.value || undefined);
          }}
        >
          <option value="">{m.view_due_date_auto()}</option>
          {#each dateProperties as prop (prop.id)}
            <option value={prop.id}>{prop.name}</option>
          {/each}
        </select>
      </label>
    {/if}
    {#if doneChoices.length > 0}
      <label class="grid min-w-0 gap-1">
        <span class="font-medium text-muted-foreground">{m.view_done_when()}</span>
        <select
          class={selectClass}
          data-testid="board-done-when"
          value={selectedDoneValue}
          onchange={(e) => {
            const value = e.currentTarget.value;
            onDoneRule(doneChoices.find((item) => item.value === value)?.rule);
          }}
        >
          <option value="">{m.view_done_none()}</option>
          {#each doneChoices as choice (choice.value)}
            <option value={choice.value}>{choice.label}</option>
          {/each}
        </select>
      </label>
    {/if}
    {#if onCardIdPrefix}
      <div class="grid min-w-0 gap-1 border-t pt-2">
        <label class="grid min-w-0 gap-1">
          <span class="font-medium text-muted-foreground">{m.board_card_id_prefix_label()}</span>
          <div class="flex items-center gap-1">
            <input
              type="text"
              maxlength={CARDS.idPrefixMaxChars}
              autocomplete="off"
              spellcheck={false}
              data-testid="board-card-id-prefix"
              placeholder={m.board_card_id_prefix_placeholder()}
              aria-invalid={prefixInvalid ? 'true' : undefined}
              class="h-8 w-full min-w-0 flex-1 rounded-lg border border-input-border bg-transparent px-2 font-mono text-base text-foreground uppercase group-data-[presentation=sheet]/surface:h-touch focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none aria-invalid:border-destructive dark:bg-input/30 fine:md:text-sm"
              bind:value={prefixDraft}
              onfocus={() => {
                editingPrefix = true;
              }}
              onblur={commitPrefix}
              onkeydown={(event) => {
                if (isComposing(event)) return;
                if (event.key === 'Enter') {
                  event.preventDefault();
                  commitPrefix();
                } else if (event.key === 'Escape') {
                  editingPrefix = false;
                  prefixDraft = cardIdPrefix ?? '';
                }
              }}
            />
            {#if cardIdPrefix}
              <button
                type="button"
                data-testid="board-card-id-prefix-clear"
                aria-label={m.board_card_id_prefix_clear()}
                title={m.board_card_id_prefix_clear()}
                class="inline-flex size-8 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                onclick={() => {
                  prefixDraft = '';
                  onCardIdPrefix(undefined);
                }}
              >
                <XIcon class="size-3.5" aria-hidden="true" />
              </button>
            {/if}
          </div>
        </label>
        {#if prefixInvalid}
          <p class="text-xs text-destructive" role="alert">{m.board_card_id_prefix_invalid()}</p>
        {:else}
          <p class="text-xs text-muted-foreground">{m.board_card_id_prefix_hint()}</p>
        {/if}
      </div>
    {/if}
  </div>
{/if}
