<!--
  The tools around a body being written (BodyEditor.svelte puts them in its
  frame): the bubble over what is chosen (SelectionBubbleBar.svelte), the
  bar over a phone's keyboard (MobileEditorToolbar.svelte), the line under
  the text (DocInfo.svelte: its length, its headings, a copy as Markdown;
  not of a synced block, which is a part of another body), and an image
  opened larger (ImageLightbox.svelte) from the bubble, or from a press on
  an image while the editor is read-only (a reader of a shared body).

  A phone is a screen of touch and of the compact width (app.css
  `--container-medium`): there the bar shows while the editor has the
  focus, and the bubble offers only what it does with a chosen image, since
  the marks, the link, the formula and a comment are on the bar. Elsewhere the bubble offers the marks over
  chosen text, once a press of the mouse that is choosing it has ended. On
  a touch screen it stands under the text, away from the screen's own menu.
-->
<script lang="ts">
  import type { Editor } from '@tiptap/core';
  import { untrack } from 'svelte';
  import { on } from 'svelte/events';
  import { MediaQuery } from 'svelte/reactivity';

  import type { InlineCommentSelection } from './body-editor.ts';
  import type { InfoNames } from './doc-info.ts';
  import DocInfo from './DocInfo.svelte';
  import { zoomImagesOf, type LightboxImage } from './image-zoom.ts';
  import ImageLightbox from './ImageLightbox.svelte';
  import MobileEditorToolbar from './MobileEditorToolbar.svelte';
  import SelectionBubbleBar from './SelectionBubbleBar.svelte';
  import { SYNCED_BLOCK_ID_ATTRIBUTE } from './synced-block-read.ts';

  interface Props {
    editor: Editor;
    /** Goes up with every change of the document or the selection. */
    changes: number;
    /** The editor can be written in now. */
    editable: boolean;
    /** The body takes files. */
    uploads: boolean;
    /** Offered in SelectionBubbleBar to attach an inline comment thread to the selection. */
    onComment?: ((selection: InlineCommentSelection) => void) | undefined;
    /** What a copy as Markdown names people, pages and files by. */
    names: InfoNames;
  }

  let { editor, changes, editable, uploads, onComment, names }: Props = $props();

  const whole = $derived(!editor.view.dom.closest(`[${SYNCED_BLOCK_ID_ATTRIBUTE}]`));

  const touch = new MediaQuery('(pointer: coarse)', false);
  // The compact width of app.css (`--container-medium`); a media query cannot read the variable.
  const compact = new MediaQuery('(max-width: 37.5rem)', false);
  const phone = $derived(touch.current && compact.current);

  /** Room below the caret as the editor scrolls it into sight on a phone: the bar's height and more. */
  const UNDER_THE_BAR = 64;

  let focused = $state(false);
  let inBubble = $state(false);
  let inBar = $state(false);
  /** Read-only / comment-only DOM selection tick inside the editor root. */
  let readSelected = $state(0);
  /** A press of the mouse is choosing text; the bubble waits for its end. */
  let choosing = $state(false);
  let zoomed = $state<LightboxImage>();
  const zoom = (image: LightboxImage): void => {
    zoomed = image;
  };

  /** Follows the focus of the editor and the presses that choose text in it. */
  function followed(current: Editor): () => void {
    // From where it is now: an editor may be given the focus as it is made, before this listens
    // (a diary's day, a card's body where it was pressed).
    focused = current.isFocused;
    // An editor taken out of the page blurs while Svelte takes it out (BodyEditor.svelte `fromEditor`).
    const focus = (): void => {
      untrack(() => (focused = true));
    };
    const blur = ({ event }: { event: FocusEvent }): void => {
      // Going on into a tool: it holds the focus from now, or Svelte would take it away
      // between this blur and its focus, and the focus would fall out of the page.
      const next = event.relatedTarget;
      const tool = next instanceof Element ? next.closest('[data-editor-tool]') : null;
      untrack(() => {
        focused = false;
        if (tool?.getAttribute('data-editor-tool') === 'bar') inBar = true;
        if (tool?.getAttribute('data-editor-tool') === 'bubble') inBubble = true;
      });
    };
    current.on('focus', focus);
    current.on('blur', blur);
    const page = current.view.dom.ownerDocument;
    // Capture so `choosing` is set before ProseMirror's own mousedown/focus handlers run:
    // otherwise `MobileEditorToolbar` mounts mid-click over a block near the bottom of a
    // short mobile viewport and steals `mouseup`, dropping the `click`.
    const pressed = on(
      current.view.dom,
      'mousedown',
      (event) => {
        choosing = event.button === 0;
      },
      { capture: true },
    );
    const released = on(page, 'mouseup', () => (choosing = false));
    // Chosen text dragged elsewhere or cancelled mid-gesture ends with no `mouseup`.
    const dropped = on(page, 'dragend', () => (choosing = false));
    const cancelled = on(page, 'pointercancel', () => (choosing = false));
    // Comment-only users select prose in a read-only editor without firing ProseMirror focus.
    const selChanged = on(page, 'selectionchange', () => {
      const sel = page.getSelection();
      const inside =
        sel !== null &&
        !sel.isCollapsed &&
        sel.anchorNode !== null &&
        current.view.dom.contains(sel.anchorNode) &&
        sel.focusNode !== null &&
        current.view.dom.contains(sel.focusNode);
      readSelected = inside ? readSelected + 1 : 0;
    });
    return () => {
      current.off('focus', focus);
      current.off('blur', blur);
      pressed();
      released();
      dropped();
      cancelled();
      selChanged();
    };
  }

  $effect(() => followed(editor));

  // On a phone the caret is kept clear of the bar over the keyboard, which lies over the body.
  $effect(() => {
    // Elsewhere ProseMirror's own: scrolled when the caret is out of sight, 5 pixels clear.
    editor.view.setProps({
      scrollThreshold: phone ? { top: 0, right: 0, bottom: UNDER_THE_BAR, left: 0 } : 0,
      scrollMargin: phone ? { top: 5, right: 5, bottom: UNDER_THE_BAR, left: 5 } : 5,
    });
  });

  // The editor's own images open on a press while it is read-only (BodyView.svelte does it where a body is only shown).
  $effect(() =>
    zoomImagesOf(editor.view.dom, zoom, {
      buttons: false,
      when: () => !editor.isEditable,
    }),
  );
</script>

<SelectionBubbleBar
  {editor}
  changes={changes + readSelected}
  {editable}
  shown={(focused || inBubble || (readSelected > 0 && onComment !== undefined)) && !choosing}
  marks={!phone}
  below={touch.current}
  bind:within={inBubble}
  {onComment}
  onZoom={zoom}
/>
{#if phone && editable && ((focused && !choosing) || inBar)}
  <MobileEditorToolbar {editor} {changes} {uploads} bind:within={inBar} {onComment} />
{/if}
<!-- After the tools, which Tab goes to from the text. -->
{#if whole}
  <DocInfo {editor} {changes} {...names} />
{/if}
<ImageLightbox image={zoomed} onclose={() => (zoomed = undefined)} />
