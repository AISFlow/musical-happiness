<!--
  A card of the board on a canvas: its title, which opens it, a chip or two of
  its options, when it is due and who it is for. A press with Ctrl, ⌘ or Shift
  selects it instead, and so does one below the title; two there open it.
  The keyboard reaches the node around it, where Enter opens it (CanvasView).
-->
<script lang="ts">
  import type { NodeProps } from '@xyflow/svelte';

  import Avatar from '$lib/components/avatar/Avatar.svelte';
  import OptionChip from '$lib/components/option-chip/OptionChip.svelte';
  import type { OptionColor } from '$lib/components/option-chip/colors.ts';
  import { PropertyValue } from '$lib/components/properties/index.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';

  import { getCanvas } from './canvas-context.ts';
  import { cardParts } from './card-parts.ts';
  import type { CardFlowNode } from './flow-nodes.ts';
  import NodeHandles from './NodeHandles.svelte';

  let { id, data, selected }: NodeProps<CardFlowNode> = $props();

  const canvas = getCanvas();
  const workspace = $derived(canvas.board.workspace);
  const card = $derived(data.card);
  const title = $derived(card.title || m['KanbanCard.untitled']());
  const parts = $derived(cardParts(card, canvas.board, canvas.view.fields.shownProperties));
  const plain = $derived(parts.chips.length === 0 && !parts.due && parts.people.length === 0);

  function onclick(event: MouseEvent): void {
    if (event.ctrlKey || event.metaKey || event.shiftKey) return;
    canvas.openCard(id);
  }
</script>

<div class={['card bg-card text-card-foreground', selected && 'chosen']}>
  <button type="button" tabindex="-1" class="title" {title} {onclick}>
    {#if card.fields.icon}<span aria-hidden="true">{card.fields.icon}</span>{/if}
    <span class="line-clamp-2 font-medium wrap-anywhere">{title}</span>
  </button>
  {#if !plain}
    <!-- svelte-ignore a11y_no_static_element_interactions (the title opens it for every reader) -->
    <div
      class="parts"
      ondblclick={() => {
        canvas.openCard(id);
      }}
    >
      {#each parts.chips as chip (chip.id)}
        <OptionChip name={chip.name} color={chip.color as OptionColor} class="chip" />
      {/each}
      {#if parts.due}
        <span class="due text-muted-foreground" title={parts.due.name}>
          <PropertyValue
            template={parts.due}
            {card}
            value={card.fields.properties[parts.due.id]}
            mode="display"
            users={workspace.users}
            locale={workspace.locale}
            regional={workspace.regional}
          />
        </span>
      {/if}
      <span class="people">
        {#each parts.people as person (person)}
          <Avatar
            name={workspace.userName(person) ?? '?'}
            colorKey={person}
            locale={workspace.locale}
            class="size-5"
          />
        {/each}
      </span>
    </div>
  {/if}
</div>
<NodeHandles />

<style>
  .card {
    display: flex;
    height: 100%;
    flex-direction: column;
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: 8px;
    padding: 7px 10px;
    font-size: 14px;
    line-height: 17px;
    box-shadow: 0 1px 2px color-mix(in oklab, var(--foreground) 12%, transparent);
  }
  .card:hover {
    background: var(--accent);
  }
  .chosen {
    border-color: var(--primary);
    box-shadow: 0 0 0 1px var(--primary);
  }
  .title {
    display: flex;
    min-height: 0;
    flex: 1;
    align-items: flex-start;
    gap: 6px;
    text-align: start;
    cursor: pointer;
    outline: none;
  }
  .parts {
    display: flex;
    height: 20px;
    flex: none;
    align-items: center;
    gap: 4px;
    overflow: hidden;
    font-size: 12px;
  }
  .parts :global(.chip) {
    padding-block: 0;
    font-size: 12px;
    line-height: 18px;
  }
  .due :global([data-slot^='property-']) {
    min-width: 0;
    min-height: 0;
    padding: 0;
    white-space: nowrap;
  }
  .people {
    display: flex;
    margin-inline-start: auto;
    flex: none;
  }
</style>
