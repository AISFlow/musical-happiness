<!--
  The note and the colour of the reader's own highlight, to be changed in its
  place in the list. What the server refuses is said under the fields, and
  what was typed stays there.
-->
<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { on } from 'svelte/events';

  import { READER } from '$lib/api/contract-bounds.ts';
  import { focusRevealed } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    HIGHLIGHT_COLORS,
    type HighlightColor,
    type ReaderHighlight,
  } from '$lib/state/reader-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import type { ReaderStore } from './reader-store.svelte.ts';

  interface Props {
    store: ReaderStore;
    highlight: ReaderHighlight;
    /** The form is done with: kept, or given up. */
    onDone: () => void;
  }

  let { store, highlight, onDone }: Props = $props();

  const uid = $props.id();
  const initialNote = untrack(() => highlight.note.trim());
  const initialColor = untrack(() => highlight.color);
  let note = $state(untrack(() => highlight.note));
  let color = $state<HighlightColor>(untrack(() => highlight.color));
  let problem = $state('');
  let noteInput = $state<HTMLTextAreaElement | null>(null);

  onMount(() => {
    focusRevealed(noteInput);
  });

  function handleEscape(node: HTMLFormElement): () => void {
    return on(node, 'keydown', (event) => {
      if (event.key !== 'Escape' || event.defaultPrevented || store.busy) return;
      event.preventDefault();
      event.stopPropagation();
      onDone();
    });
  }

  const names: Record<HighlightColor, () => string> = {
    yellow: m.reader_color_yellow,
    green: m.reader_color_green,
    blue: m.reader_color_blue,
    pink: m.reader_color_pink,
  };

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (store.busy) return;
    const nextNote = note.trim();
    const change: { note?: string; color?: HighlightColor } = {};
    if (nextNote !== initialNote) change.note = nextNote;
    if (color !== initialColor) change.color = color;
    if (change.note === undefined && change.color === undefined) {
      onDone();
      return;
    }
    problem = '';
    if (await store.editHighlight(highlight, change)) onDone();
    else problem = store.notice;
  }
</script>

<form class="edit" onsubmit={save} {@attach handleEscape} data-testid="reader-highlight-edit">
  <fieldset class="colors">
    <legend class="legend">{m.reader_highlight_color()}</legend>
    {#each HIGHLIGHT_COLORS as one (one)}
      <label class="swatch" data-color={one}>
        <input type="radio" name="{uid}-color" value={one} bind:group={color} />
        <span>{names[one]()}</span>
      </label>
    {/each}
  </fieldset>
  <Textarea
    bind:ref={noteInput}
    bind:value={note}
    aria-label={m.reader_highlight_note()}
    placeholder={m.reader_highlight_note()}
    rows={3}
    maxlength={READER.highlightNoteMaxChars}
    data-testid="reader-highlight-edit-note"
  />
  {#if problem}
    <p class="problem" role="alert" data-testid="reader-highlight-edit-problem">{problem}</p>
  {/if}
  <div class="actions">
    <Button
      type="submit"
      size="sm"
      disabled={store.busy}
      class="roomy:min-h-touch"
      data-testid="reader-highlight-edit-save"
    >
      {m.reader_highlight_edit_save()}
    </Button>
    <Button type="button" size="sm" variant="ghost" class="roomy:min-h-touch" onclick={onDone}>
      {m.shared_cancel()}
    </Button>
  </div>
</form>

<style>
  .edit {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
    margin-top: 0.375rem;
  }

  .colors {
    display: flex;
    flex-wrap: wrap;
    gap: 0.375rem;
  }

  .legend {
    width: 100%;
    margin-bottom: 0.25rem;
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }

  .swatch {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
    min-height: 2rem;
    padding: 0 0.5rem;
    border: 1px solid var(--border);
    border-inline-start: 4px solid var(--swatch, var(--border));
    border-radius: var(--radius);
    font-size: 0.8125rem;
  }

  .swatch:has(input:focus-visible) {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }

  .swatch[data-color='yellow'] {
    --swatch: var(--option-yellow);
  }

  .swatch[data-color='green'] {
    --swatch: var(--option-green);
  }

  .swatch[data-color='blue'] {
    --swatch: var(--option-blue);
  }

  .swatch[data-color='pink'] {
    --swatch: var(--option-pink);
  }

  .actions {
    display: flex;
    gap: 0.25rem;
  }

  .problem {
    color: var(--destructive);
    font-size: 0.8125rem;
  }

  @media (pointer: coarse) {
    .swatch {
      min-height: var(--spacing-touch, 2.75rem);
    }
  }
</style>
