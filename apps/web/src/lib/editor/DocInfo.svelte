<!--
  The line under a body in its editor: how long the body is, which opens
  what is known of it (its numbers, its tasks, its headings to go to), and a
  button that copies it as Markdown.

  Under the text and not over it: the editor comes in the place of the body
  as it was read, where a press put the caret, and nothing may move that
  text. The styles are here and not Tailwind's, whose classes would go into
  the first screen's sheet; so no class here may have the name of one of them.
-->
<script lang="ts">
  import { isNodeEmpty, type Editor } from '@tiptap/core';
  import CheckIcon from '@lucide/svelte/icons/check';
  import CopyIcon from '@lucide/svelte/icons/copy';
  import type { Node as DocumentNode } from '@tiptap/pm/model';
  import { onDestroy } from 'svelte';
  import { createSubscriber } from 'svelte/reactivity';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { fingerPointer, insets } from '$lib/layout/room.svelte.ts';
  import * as Popover from '$lib/ui/popover/index.js';

  import { copyWhenRead } from './copy-text.ts';
  import { goToHeading, markdownOf, type InfoNames } from './doc-info.ts';
  import { docStats } from './doc-stats.ts';
  import { REFERENCE_ID_ATTRIBUTE } from './drawing.ts';

  interface Props extends InfoNames {
    editor: Editor;
    /** Goes up with every change of the document or the selection. */
    changes: number;
  }

  let { editor, changes, person, references, loadAttachments }: Props = $props();

  /** How long the button says what came of a press, in milliseconds: a failure takes longer to read. */
  const SAID_FOR = { copied: 2000, failed: 8000 };

  let open = $state(false);
  let trigger = $state<HTMLButtonElement>();
  let popover = $state<HTMLElement | null>(null);
  /** A heading was gone to: the focus follows once the popover is closed. */
  let gone = false;
  let said = $state<'copied' | 'failed'>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  onDestroy(() => {
    clearTimeout(timer);
  });

  // The same document as long as only the selection changes, so that nothing is counted again.
  const docOf = (current: Editor, _changes: number): DocumentNode => current.state.doc;
  const doc = $derived(docOf(editor, changes));

  /**
   * What a heading says where it holds no text. A page's title is read as it is drawn: to
   * ask for one here could start a request, which nothing derived may.
   */
  function leafText(leaf: DocumentNode): string {
    if (leaf.type.name === 'mention') return `@${person(String(leaf.attrs.userId))}`;
    if (leaf.type.name === 'inlineMath') return String(leaf.attrs.latex);
    if (leaf.type.name !== 'reference') return ' ';
    const id = CSS.escape(String(leaf.attrs.id));
    const drawn = editor.view.dom.querySelector(`[${REFERENCE_ID_ATTRIBUTE}="${id}"]`);
    return drawn?.querySelector('.reference-title')?.textContent ?? drawn?.textContent ?? '';
  }
  const stats = $derived(docStats(doc));
  /** Read again each time a page named in the text is drawn anew: its title came, or is another. */
  const drawnAnew = $derived(
    createSubscriber((update) => {
      const observer = new MutationObserver(update);
      observer.observe(editor.view.dom, { subtree: true, attributeFilter: ['data-drawn'] });
      return () => {
        observer.disconnect();
      };
    }),
  );
  const outline = $derived.by(() => {
    if (!open) return [];
    drawnAnew();
    return docStats(doc, leafText).headings;
  });

  const counted = (value: number): string => value.toLocaleString(getLocale());
  // Korean counts a text by its letters, English by its words.
  const length = $derived(getLocale() === 'ko' ? stats.characters : stats.words);
  const summary = $derived(
    length === 1
      ? m.editor_info_summary_one({ minutes: counted(stats.minutes) })
      : m.editor_info_summary({ length: counted(length), minutes: counted(stats.minutes) }),
  );
  /** The level the outline starts at: a body whose headings are all of level 2 is not indented. */
  const top = $derived(Math.min(...outline.map(({ level }) => level)));

  function say(what: 'copied' | 'failed'): void {
    clearTimeout(timer);
    said = what;
    timer = setTimeout(() => {
      said = undefined;
    }, SAID_FOR[what]);
  }

  function copy(): void {
    // Within the press, no `await` before the clipboard is asked (WebKit).
    copyWhenRead(markdownOf(editor, { person, references, loadAttachments })).then(
      () => {
        say('copied');
      },
      () => {
        say('failed');
      },
    );
  }

  function go(pos: number): void {
    gone = goToHeading(editor, pos);
    open = false;
  }

  /** It opens to be read, so the focus is on it as a whole; Tab goes on to its first heading. */
  function focusFirst(event: Event): void {
    event.preventDefault();
    popover?.focus({ preventScroll: true });
  }

  function focusAfter(event: Event): void {
    if (!gone) return;
    gone = false;
    event.preventDefault();
    // Under a finger the keyboard would come up over the heading, so the focus stays here.
    if (editor.isEditable && !fingerPointer.current) editor.view.focus();
    else trigger?.focus({ preventScroll: true });
  }
</script>

<div class="line" data-print-hide data-testid="doc-info">
  <Popover.Root bind:open>
    <Popover.Trigger>
      {#snippet child({ props }: { props: Record<string, unknown> })}
        <button
          {...props}
          bind:this={trigger}
          type="button"
          class="quiet"
          data-testid="doc-info-open"
        >
          {summary}<span class="sr-only">, {m.editor_info()}</span>
        </button>
      {/snippet}
    </Popover.Trigger>
    <Popover.Content
      bind:ref={popover}
      align="start"
      collisionPadding={insets.collisionPadding}
      aria-label={m.editor_info()}
      onOpenAutoFocus={focusFirst}
      onCloseAutoFocus={focusAfter}
    >
      <dl class="numbers">
        <div>
          <dt>{m.editor_info_characters()}</dt>
          <dd>{counted(stats.characters)}</dd>
        </div>
        <div>
          <dt>{m.editor_info_characters_no_spaces()}</dt>
          <dd>{counted(stats.charactersWithoutSpaces)}</dd>
        </div>
        <div>
          <dt>{m.editor_info_words()}</dt>
          <dd>{counted(stats.words)}</dd>
        </div>
        <div>
          <dt>{m.editor_info_reading()}</dt>
          <dd>{m.editor_info_minutes({ minutes: counted(stats.minutes) })}</dd>
        </div>
        {#if stats.tasks.total > 0}
          {@const done = counted(stats.tasks.done)}
          {@const total = counted(stats.tasks.total)}
          <div>
            <dt>{m.editor_info_tasks()}</dt>
            <dd>
              <span aria-hidden="true">✓ {done}/{total}</span>
              <span class="sr-only">{m.editor_info_tasks_done({ done, total })}</span>
            </dd>
          </div>
        {/if}
      </dl>
      {#if outline.length > 0}
        <nav aria-label={m.editor_info_outline()}>
          <ul class="headings">
            {#each outline as { pos, level, text } (pos)}
              <li>
                <button
                  type="button"
                  class="heading"
                  style:--depth={level - top}
                  onclick={() => {
                    go(pos);
                  }}
                >
                  {text}
                </button>
              </li>
            {/each}
          </ul>
        </nav>
      {/if}
    </Popover.Content>
  </Popover.Root>
  <button
    type="button"
    class="quiet"
    data-testid="copy-markdown"
    disabled={isNodeEmpty(doc)}
    onclick={copy}
  >
    {#if said === 'copied'}
      <CheckIcon aria-hidden="true" />
      {m.ui_copied()}
    {:else}
      <CopyIcon aria-hidden="true" />
      {m.editor_copy_markdown()}
    {/if}
  </button>
  <!-- In the page from the start: a live region made with its words is often not read. -->
  <p class="said" data-failed={said === 'failed' || undefined} role="status">
    {#if said === 'copied'}
      {m.editor_copied_markdown()}
    {:else if said === 'failed'}
      {m.editor_copy_markdown_failed()}
    {/if}
  </p>
</div>

<style>
  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    column-gap: 0.25rem;
    margin-top: 0.25rem;
    /* The words of the buttons line up with the text above them. */
    margin-inline: -0.375rem;
    color: var(--muted-foreground);
    font-size: var(--text-sm);
  }
  .quiet {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
    min-height: 1.75rem;
    padding-inline: 0.375rem;
    border-radius: var(--radius-md);
    font-variant-numeric: tabular-nums;
  }
  .quiet :global(svg) {
    width: 0.875rem;
    height: 0.875rem;
  }
  .quiet:disabled {
    opacity: 0.5;
  }
  .quiet:focus-visible,
  .heading:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
  @media (hover: hover) {
    .quiet:not(:disabled):hover,
    .heading:hover {
      background: var(--muted);
      color: var(--foreground);
    }
  }
  .said {
    min-width: 0;
    margin: 0;
    color: var(--destructive);
  }
  /* The button shows that it copied; this is for who does not see it. */
  .said:not([data-failed]) {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  .numbers {
    display: grid;
    gap: 0.25rem;
    margin: 0;
  }
  .numbers div {
    display: flex;
    justify-content: space-between;
    gap: 1rem;
  }
  .numbers dt {
    color: var(--muted-foreground);
  }
  .numbers dd {
    margin: 0;
    font-variant-numeric: tabular-nums;
  }
  .headings {
    max-height: min(18rem, 40dvh);
    margin: 0;
    padding: 0.5rem 0 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    border-top: 1px solid var(--border);
    list-style: none;
  }
  .heading {
    display: block;
    width: 100%;
    min-height: 1.75rem;
    padding: 0.25rem 0.375rem 0.25rem calc(0.375rem + var(--depth) * 0.75rem);
    border-radius: var(--radius-md);
    overflow-wrap: anywhere;
    text-align: start;
  }
  /* A finger's room (`roomy` in app.css): the reader's choice, or the pointer where none was made. */
  :global([data-density='comfortable']) :is(.quiet, .heading) {
    min-width: var(--spacing-touch);
    min-height: var(--spacing-touch);
  }
  @media (pointer: coarse) {
    :global(html:not([data-density])) :is(.quiet, .heading) {
      min-width: var(--spacing-touch);
      min-height: var(--spacing-touch);
    }
  }
</style>
