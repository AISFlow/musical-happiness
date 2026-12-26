<!--
  The heading of a column: its name, how many cards it shows, and what it is
  dragged by where the columns have an order of their own. While the column is
  renamed (`renaming`) a field for the name stands in its place: Enter or
  leaving it saves, Escape does not, and the focus goes back to the heading.
-->
<script lang="ts">
  import { tick } from 'svelte';

  import OptionChip from '$lib/components/option-chip/OptionChip.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isComposing } from '$lib/keys.ts';
  import type { PropertyOption } from '$lib/logic/wire.ts';
  import { Input } from '$lib/ui/input/index.js';

  import { columnIdOf } from './kanban.ts';

  interface Props {
    option: PropertyOption;
    /** The name the column shows. */
    name: string;
    /** The column is an option of a select property: its name is the option's, in its colour. */
    named: boolean;
    /** How many cards the column shows; undefined where its limit says so (CardLimit.svelte). */
    count: number | undefined;
    /** The id of the name, which names the column and its list. */
    nameId: string;
    /** The heading is what the column is dragged by. */
    orderable: boolean;
    /** Carried by keyboard drag: the heading stands in for the column and holds the focus. */
    lifted: boolean;
    renaming: boolean;
    helpId: string;
    /** The renaming ended; `label` where the option gets another name. */
    onRenamed: (label: string | undefined) => void;
  }

  let {
    option,
    name,
    named,
    count,
    nameId,
    orderable,
    lifted,
    renaming,
    helpId,
    onRenamed,
  }: Props = $props();

  let draft = $state('');
  let field = $state<HTMLInputElement | null>(null);
  let handle = $state<HTMLElement | null>(null);

  $effect(() => {
    if (!renaming) return;
    draft = option.label;
    void tick().then(() => {
      field?.focus();
      field?.select();
    });
  });

  async function endRename(save: boolean): Promise<void> {
    if (!renaming) return;
    const text = draft.trim();
    onRenamed(save && text !== '' && text !== option.label ? text : undefined);
    await tick();
    handle?.focus();
  }
</script>

{#snippet label()}
  <h2 id={nameId} class="flex min-w-0 items-center text-sm font-medium">
    {#if named}
      <OptionChip name={option.label} color={option.color} />
    {:else}
      <span class="truncate" title={name}>{name}</span>
    {/if}
  </h2>
  {#if count !== undefined}
    <span class="shrink-0 text-xs text-muted-foreground" data-column-count>
      <span aria-hidden="true">{count}</span>
      <span class="sr-only">{m.kanban_card_count({ count })}</span>
    </span>
  {/if}
{/snippet}

{#if renaming}
  <Input
    bind:ref={field}
    bind:value={draft}
    aria-label={m.kanban_group_name()}
    autocomplete="off"
    enterkeyhint="done"
    class="mx-1 h-8 min-w-0 flex-1 bg-background roomy:h-10 roomy:text-base"
    onblur={() => void endRename(true)}
    onkeydown={(event: KeyboardEvent) => {
      if (isComposing(event)) return;
      if (event.key === 'Enter') {
        event.preventDefault();
        void endRename(true);
      } else if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        void endRename(false);
      }
    }}
  />
{:else if orderable}
  <!-- Heading stays outside role="button" so screen readers list h2; sibling handle takes drags. -->
  <div class="relative flex min-h-8 min-w-0 flex-1 items-center gap-2 self-stretch pl-2">
    <div
      bind:this={handle}
      data-drag-handle
      data-drag-scope="column"
      data-drag-carried={lifted ? columnIdOf(option.id) : undefined}
      data-column-heading={option.id}
      role="button"
      tabindex="0"
      aria-label={name}
      aria-describedby={helpId}
      class="absolute inset-0 cursor-grab rounded-md outline-none select-none [-webkit-touch-callout:none] focus-visible:ring-2 focus-visible:ring-ring"
    ></div>
    <div class="pointer-events-none relative flex min-w-0 items-center gap-2 select-none">
      {@render label()}
    </div>
  </div>
{:else}
  <div
    data-column-heading={option.id}
    class="flex min-h-8 min-w-0 flex-1 items-center gap-2 self-stretch pl-2"
  >
    {@render label()}
  </div>
{/if}
