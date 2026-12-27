<!--
  Words written on the canvas itself: shown as they are, and a field in their
  place while they are being written (Whiteboard.editing). Leaving the field
  writes them. Enter ends a single line, and Escape leaves it as it was;
  several lines end with Escape, or Ctrl or ⌘ with Enter, and are kept. What
  another person writes meanwhile does not change what is being typed.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { cutText } from '$lib/logic/canvas-items.ts';

  interface Props {
    value: string;
    /** The most characters it takes. */
    max: number;
    /** Names the field; shown faintly where there are no words yet. */
    label: string;
    editing: boolean;
    multiline?: boolean;
    onWrite: (text: string) => void;
    onCancel: () => void;
  }

  let { value, max, label, editing, multiline = false, onWrite, onCancel }: Props = $props();

  let cancelled = false;

  function open(field: HTMLTextAreaElement | HTMLInputElement): () => void {
    cancelled = false;
    field.value = untrack(() => value);
    // The press that opened it is over once the frame is: a focus before it would be taken away.
    const frame = requestAnimationFrame(() => {
      field.focus({ preventScroll: true });
      // A line is chosen whole, to be written anew; more is gone on with at its end.
      if (field instanceof HTMLInputElement) field.select();
      else field.setSelectionRange(field.value.length, field.value.length);
    });
    return () => {
      cancelAnimationFrame(frame);
    };
  }

  function onkeydown(event: KeyboardEvent): void {
    // The canvas has keys of its own: none of what is typed is for them.
    event.stopPropagation();
    if (event.isComposing) return;
    const field = event.currentTarget as HTMLElement;
    if (event.key === 'Escape') cancelled = !multiline;
    else if (event.key !== 'Enter' || (multiline && !event.ctrlKey && !event.metaKey)) return;
    event.preventDefault();
    const node = field.closest<HTMLElement>('.svelte-flow__node');
    field.blur();
    node?.focus({ preventScroll: true });
  }

  function onblur(event: FocusEvent): void {
    const field = event.currentTarget as HTMLTextAreaElement | HTMLInputElement;
    if (cancelled) onCancel();
    else onWrite(cutText(field.value, max));
  }
</script>

{#if editing && multiline}
  <textarea
    {@attach open}
    class="nodrag nopan nowheel nokey"
    aria-label={label}
    maxlength={max}
    {onkeydown}
    {onblur}></textarea>
{:else if editing}
  <input
    {@attach open}
    class="nodrag nopan nokey"
    type="text"
    aria-label={label}
    maxlength={max}
    {onkeydown}
    {onblur}
  />
{:else}
  <span class={['words', value === '' && 'empty']}>{value || label}</span>
{/if}

<style>
  .words {
    max-height: 100%;
    overflow: hidden;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .empty {
    opacity: 0.55;
  }
  textarea,
  input {
    width: 100%;
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: inherit;
    outline: none;
    resize: none;
    user-select: text;
  }
  textarea {
    height: 100%;
  }
</style>
