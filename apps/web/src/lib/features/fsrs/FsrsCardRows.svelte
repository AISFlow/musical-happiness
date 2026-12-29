<!--
  The cards of the deck that are shown, a hundred at a time: what each is, its front, the
  way to its source, its rewording and its removal.
-->
<script lang="ts">
  import ExternalLinkIcon from '@lucide/svelte/icons/external-link';
  import PencilIcon from '@lucide/svelte/icons/pencil';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import MathText from '$lib/components/math/MathText.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isLeech } from '$lib/logic/fsrs-deck-filter.ts';
  import type { FsrsCardView } from '$lib/state/fsrs-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { cardKindLabel, cardStateLabel, sourceKindLabel } from './fsrs-labels.ts';

  interface Props {
    cards: readonly FsrsCardView[];
    /** What the cards were chosen by: another choice is listed from its start. */
    choice: string;
    busyIds: ReadonlySet<string>;
    /** The card whose source could not be opened. */
    unavailableId: string | undefined;
    /** Whether the plan lets the cards be changed. */
    canEdit: boolean;
    onJump: (card: FsrsCardView) => void;
    onEdit: (card: FsrsCardView) => void;
    onRemove: (cardId: string) => void;
  }

  let { cards, choice, busyIds, unavailableId, canEdit, onJump, onEdit, onRemove }: Props =
    $props();

  const STEP = 100;
  let most = $derived.by(() => {
    const _choice = choice;
    return STEP;
  });
  const left = $derived(cards.length - most);
</script>

<ul class="flex flex-col gap-2.5" data-testid="fsrs-card-list">
  {#each cards.slice(0, most) as card (card.id)}
    <li
      class="flex flex-col gap-2 rounded-xl border bg-background p-3.5"
      data-testid="fsrs-card-item"
      data-card-id={card.id}
    >
      <div class="flex items-start justify-between gap-2">
        <div class="flex min-w-0 flex-wrap items-center gap-1.5">
          <span class="rounded-full border bg-muted/60 px-2 py-0.5 text-xs font-medium">
            {cardKindLabel(card.cardKind)}
          </span>
          <span class="rounded-full border px-2 py-0.5 text-xs text-muted-foreground">
            {cardStateLabel(card.state)}
          </span>
          {#if isLeech(card)}
            <span
              class="rounded-full border border-border bg-option-orange px-2 py-0.5 text-xs font-medium text-foreground"
              data-testid="fsrs-card-lapses"
            >
              {m.fsrs_lapses({ count: card.lapses })}
            </span>
          {/if}
          {#each new Set(card.tags) as tag (tag)}
            <span
              class="rounded-full bg-muted px-2 py-0.5 text-xs break-words text-muted-foreground"
            >
              #{tag}
            </span>
          {/each}
        </div>

        <div class="flex shrink-0 items-center gap-1">
          {#if card.source}
            <Button
              type="button"
              variant="ghost"
              size="sm"
              title={m.fsrs_source_jump()}
              class="h-7 gap-1 px-2 text-xs text-muted-foreground hover:text-foreground"
              data-testid="fsrs-card-source-jump"
              onclick={() => {
                onJump(card);
              }}
            >
              <ExternalLinkIcon class="size-3.5" aria-hidden="true" />
              <span>{sourceKindLabel(card.source.kind)}</span>
            </Button>
          {/if}
          {#if canEdit}
            <IconButton
              label={m.fsrs_edit_card()}
              disabled={busyIds.has(card.id)}
              data-testid="fsrs-card-edit"
              class="size-7 text-muted-foreground"
              onclick={() => {
                onEdit(card);
              }}
            >
              <PencilIcon class="size-3.5" />
            </IconButton>
          {/if}
          <IconButton
            label={m.fsrs_delete_card()}
            disabled={busyIds.has(card.id)}
            data-testid="fsrs-card-delete"
            class="size-7 text-muted-foreground hover:text-destructive"
            onclick={() => {
              onRemove(card.id);
            }}
          >
            <Trash2Icon class="size-3.5" />
          </IconButton>
        </div>
      </div>

      <div class="text-sm break-words text-foreground" data-testid="fsrs-card-front">
        <MathText text={card.front} />
      </div>

      {#if unavailableId === card.id}
        <p
          class="rounded-md border border-destructive/30 bg-destructive/10 px-2.5 py-1.5 text-xs text-destructive"
          role="alert"
          data-testid="fsrs-source-unavailable"
        >
          {m.fsrs_source_unavailable()}
        </p>
      {/if}
    </li>
  {/each}
</ul>
{#if left > 0}
  <Button
    type="button"
    variant="outline"
    size="sm"
    class="self-center"
    data-testid="fsrs-show-more"
    onclick={() => {
      most += STEP;
    }}
  >
    {m.fsrs_show_more({ count: Math.min(left, STEP) })}
  </Button>
{/if}
