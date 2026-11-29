<!--
  The alternative text (`alt`) of a selected image in the body editor, edited
  in the selection bubble (`SelectionBubbleBar.svelte`). Opens pre-filled with
  the image's current `alt`, saves on Enter or the save button (an empty field
  clears `alt`), and cancels on Escape without closing a surrounding dialog.
-->
<script lang="ts">
  import CheckIcon from '@lucide/svelte/icons/check';
  import type { Editor } from '@tiptap/core';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isComposing } from '$lib/keys.ts';

  import { MAX_IMAGE_ALT, selectedImageOf, setImageAlt } from './image-alt.ts';

  interface Props {
    editor: Editor;
    ondone: () => void;
  }

  let { editor, ondone }: Props = $props();

  let draft = $state('');

  /** Initializes and focuses the input once when mounted. */
  function opened(field: HTMLInputElement): void {
    const start = selectedImageOf(editor)?.alt ?? '';
    draft = start;
    field.value = start;
    field.focus();
    field.select();
  }

  function done(): void {
    editor.view.focus();
    ondone();
  }

  function save(): void {
    setImageAlt(editor, draft);
    done();
  }

  function keys(event: KeyboardEvent): void {
    if (isComposing(event)) return;
    if (event.key === 'Enter') {
      event.preventDefault();
      save();
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      done();
    }
  }
  function buttonKeys(event: KeyboardEvent): void {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      done();
    }
  }
</script>

<input
  class="doc-alt-field"
  type="text"
  enterkeyhint="done"
  maxlength={MAX_IMAGE_ALT}
  aria-label={m.editor_image_alt()}
  placeholder={m.editor_image_alt_placeholder()}
  data-testid="image-alt-input"
  bind:value={draft}
  onkeydown={keys}
  {@attach opened}
/>
<button
  type="button"
  data-format="alt-save"
  aria-label={m.editor_image_alt_save()}
  title={m.editor_image_alt_save()}
  onclick={save}
  onkeydown={buttonKeys}
>
  <CheckIcon aria-hidden="true" />
</button>

<style>
  .doc-alt-field {
    flex: 1 1 auto;
    min-width: 0;
    width: min(18rem, calc(100vw - 5rem));
    height: 2rem;
    padding: 0 0.5rem;
    border: 1px solid var(--input-border);
    border-radius: var(--radius-md);
    background: var(--background);
    color: var(--foreground);
    /* No smaller than this, or a phone zooms in when the field takes the focus. */
    font-size: var(--text-base);
  }
  .doc-alt-field:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }
  @media (pointer: coarse) {
    .doc-alt-field {
      height: 2.75rem;
    }
  }
</style>
