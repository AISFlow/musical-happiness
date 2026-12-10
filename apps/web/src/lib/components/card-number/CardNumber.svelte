<!--
  A card's identifier on its board: shown as a crisp monospace unique key pill
  (`LAB-42`) when the board defines a `cardIdPrefix`, or as `#12` otherwise.
  When `copyable` is enabled (in card headers/dialogs), clicking copies the
  key to the clipboard with quiet visual and screen-reader feedback.
-->
<script lang="ts">
  import CheckIcon from '@lucide/svelte/icons/check';
  import CopyIcon from '@lucide/svelte/icons/copy';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { cardNumberText, formatCardKey } from '$lib/logic/card-numbers.ts';

  interface Props {
    number: number | undefined;
    /** Pre-formatted unique card key (`LAB-42`), taking precedence over `prefix` + `number`. */
    cardKey?: string | undefined;
    /** Optional board `cardIdPrefix` fallback for deriving `PREFIX-N`. */
    prefix?: string | null | undefined;
    /** When true and a `cardKey` is shown, renders an interactive click-to-copy badge. */
    copyable?: boolean;
    class?: string;
  }

  let { number, cardKey, prefix, copyable = false, class: className }: Props = $props();

  const resolvedKey = $derived(cardKey ?? formatCardKey(prefix, number));
  let copied = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined;

  $effect(() => () => {
    if (timer) clearTimeout(timer);
  });

  async function copyKey(event: MouseEvent): Promise<void> {
    event.stopPropagation();
    if (!resolvedKey) return;
    try {
      await navigator.clipboard.writeText(resolvedKey);
      copied = true;
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => {
        copied = false;
      }, 1600);
    } catch {
      copied = false;
      return;
    }
  }
</script>

{#if resolvedKey}
  {#if copyable}
    <button
      type="button"
      data-slot="card-number"
      data-number={number}
      data-card-key={resolvedKey}
      aria-label={copied
        ? m.card_key_copied({ key: resolvedKey })
        : m.card_key_copy({ key: resolvedKey })}
      title={copied
        ? m.card_key_copied({ key: resolvedKey })
        : m.card_key_copy({ key: resolvedKey })}
      class={[
        'inline-flex shrink-0 items-center gap-1 rounded border border-border bg-muted/60 px-1.5 py-0.5 font-mono text-xs font-medium tracking-tight text-foreground tabular-nums hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none',
        className,
      ]}
      onclick={(event) => void copyKey(event)}
    >
      <span>{resolvedKey}</span>
      {#if copied}
        <CheckIcon class="size-3 shrink-0 text-primary" aria-hidden="true" />
      {:else}
        <CopyIcon class="size-3 shrink-0 text-muted-foreground" aria-hidden="true" />
      {/if}
    </button>
    <span class="sr-only" role="status" aria-live="polite">
      {copied ? m.card_key_copied({ key: resolvedKey }) : ''}
    </span>
  {:else}
    <span
      data-slot="card-number"
      data-number={number}
      data-card-key={resolvedKey}
      class={[
        'inline-flex shrink-0 items-center rounded border border-border bg-muted/60 px-1 py-0.5 font-mono text-xs leading-none font-medium tracking-tight text-muted-foreground tabular-nums',
        className,
      ]}
    >
      <span aria-hidden="true">{resolvedKey}</span>
      <span class="sr-only">{` ${m.card_key_said({ key: resolvedKey })} `}</span>
    </span>
  {/if}
{:else if number !== undefined}
  <span
    data-slot="card-number"
    data-number={number}
    class={['shrink-0 font-normal text-muted-foreground tabular-nums', className]}
  >
    <span aria-hidden="true">{cardNumberText(number)}</span>
    <!-- Apart from the words around it, which a screen reader would run into it. -->
    <span class="sr-only">{` ${m.card_number_said({ number })} `}</span>
  </span>
{/if}
