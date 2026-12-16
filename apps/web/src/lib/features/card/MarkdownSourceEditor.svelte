<!--
  A body edited as rich text (`children`, the editor) or as its Markdown
  (markdown-source.ts): a switch below it, `리치 편집 | 마크다운 원문`, or
  ⌘⇧M / Ctrl+Shift+M, goes from one to the other. The editor stays where it
  is while the Markdown is shown, hidden, so that the body is still edited
  together; what the text changed goes into it on the way back, or with ⌘S /
  Ctrl+S, and nothing else: others' edits to the blocks the text left as
  they were stay, and where others changed the same blocks meanwhile nothing
  goes in and it says so, the body to be read again as text.

  In the text, Tab indents and Shift+Tab takes the indent away; after Escape
  the next Tab moves the focus on, as it does anywhere. Text not yet put in
  the body is not lost: leaving the page or the card puts it in, before its
  room is left, and closing the window asks first. Markdown the body cannot
  hold says so, and stays to be fixed. While edits are suggested (제안 mode) the
  switch is not offered: a block written back from the text would be one
  suggestion of all of it; text shown when suggesting starts goes in as the
  edit it was written as.
-->
<script lang="ts" module>
  import { noteChunkFailure } from '$lib/chunk-reload.svelte.ts';
  import type { changedRange, readSource, Source, sourceOf } from '$lib/editor/markdown-source.ts';

  interface MarkdownSourceModule {
    sourceOf: typeof sourceOf;
    readSource: typeof readSource;
    changedRange: typeof changedRange;
  }
  let markdownSourceMod: MarkdownSourceModule | undefined;
  let markdownSourcePromise: Promise<MarkdownSourceModule | undefined> | undefined;

  function loadMarkdownSource(): Promise<MarkdownSourceModule | undefined> {
    if (markdownSourceMod) return Promise.resolve(markdownSourceMod);
    return (markdownSourcePromise ??= import('$lib/editor/markdown-source.ts').then(
      (mod) => {
        markdownSourceMod = mod;
        return mod;
      },
      () => {
        markdownSourcePromise = undefined;
        void noteChunkFailure();
        return undefined;
      },
    ));
  }
</script>

<script lang="ts">
  import type { Editor as TiptapEditor } from '@tiptap/core';
  import { tick, untrack, type Snippet } from 'svelte';
  import { on } from 'svelte/events';

  import type { ReferenceDrawing } from '$lib/editor/reference-chip.ts';
  import { SUGGEST_META } from '$lib/editor/suggestion-actions.ts';
  import { toStoredDoc, validateDoc, type DocNode } from '$lib/editor/schema.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';

  import type { FooterHost } from './inline-review-bridge.svelte.ts';

  interface Props {
    /** The body's editor, once made. */
    editor: TiptapEditor | undefined;
    references?: ReferenceDrawing | undefined;
    /** The body may be written in: the switch is offered. */
    enabled: boolean;
    /** Edits are suggested (제안 mode): the switch is not offered. */
    suggesting?: boolean;
    /** Runs `flush` just before the body's room is left or settled; optional `hasDraft` tells whether uncommitted text awaits. */
    leaving?:
      ((flush: () => void, hasDraft?: () => boolean) => (() => void) | undefined) | undefined;
    /** Optional enclosing review bar host so both share one aligned footer row. */
    footerHost?: FooterHost | undefined;
    children: Snippet;
  }

  let {
    editor,
    references,
    enabled,
    suggesting = false,
    leaving,
    footerHost,
    children,
  }: Props = $props();

  const INDENT = '  ';
  const uid = $props.id();
  const hosted = $derived(footerHost?.active === true);

  let mode = $state<'rich' | 'source'>('rich');
  let source = $state.raw<Source | undefined>();
  let text = $state('');
  /** Why the text could not go into the body: Markdown it cannot hold, or others' edits to the same blocks. */
  let problem = $state<'invalid' | 'conflict' | undefined>();
  let area = $state<HTMLTextAreaElement>();
  /** After Escape, Tab moves the focus on. */
  let tabMoves = false;

  const dirty = $derived(mode === 'source' && source !== undefined && text !== source.text);
  const offered = $derived(enabled && !suggesting);

  let openingSource = 0;

  function namesOf(shown: TiptapEditor): Parameters<typeof sourceOf>[1] {
    return {
      titleOf: (id) => references?.shown(id)?.title,
      canonical: (node) => shown.schema.nodeFromJSON(node).toJSON() as DocNode,
    };
  }

  function blocksOf(shown: TiptapEditor): DocNode[] {
    return shown.getJSON().content as DocNode[];
  }

  const liveEditor = (): TiptapEditor | undefined =>
    editor && !editor.isDestroyed ? editor : undefined;

  async function toSource(): Promise<void> {
    const shown = liveEditor();
    if (!shown) return;
    const token = ++openingSource;
    const md = await loadMarkdownSource();
    if (!md || token !== openingSource || liveEditor() !== shown || !offered) return;
    source = md.sourceOf(blocksOf(shown), namesOf(shown));
    text = source.text;
    problem = undefined;
    mode = 'source';
    await tick();
    if (token === openingSource) area?.focus();
  }

  /**
   * Puts what the text changed into the body; says whether it could. `edited`: as the
   * edit it was written as, which suggesting does not track.
   */
  function commit(edited = false): boolean {
    const shown = editor;
    const md = markdownSourceMod;
    if (!shown || shown.isDestroyed || !source || !md || text === source.text) return true;
    const names = namesOf(shown);
    const range = md.changedRange(
      source.blocks,
      md.readSource(text, source),
      blocksOf(shown),
      names.canonical,
    );
    if (range === 'conflict') {
      problem = 'conflict';
      return false;
    }
    if (range) {
      try {
        const nodes = range.blocks.map((block) => {
          const node = shown.schema.nodeFromJSON(block);
          node.check();
          return node;
        });
        const { doc } = shown.state;
        const starts: number[] = [];
        doc.forEach((_, offset) => {
          starts.push(offset);
        });
        starts.push(doc.content.size);
        const end = doc.content.size;
        const tr = shown.state.tr.replaceWith(
          starts[range.start] ?? end,
          starts[range.end] ?? end,
          nodes,
        );
        const paragraph = shown.schema.nodes.paragraph;
        if (tr.doc.childCount === 0 && paragraph) tr.insert(0, paragraph.create());
        tr.doc.check();
        if (validateDoc(toStoredDoc(tr.doc.toJSON() as DocNode)).length > 0) {
          problem = 'invalid';
          return false;
        }
        if (edited) tr.setMeta(SUGGEST_META, true);
        shown.view.dispatch(tr);
        // Not taken (while suggesting, what takes no suggestion mark): the text stays here.
        if (shown.state.doc === doc) {
          problem = 'invalid';
          return false;
        }
      } catch {
        problem = 'invalid';
        return false;
      }
    }
    problem = undefined;
    source = md.sourceOf(blocksOf(shown), names);
    return true;
  }

  /** Reads the body anew as text, what the text held not put in. */
  function reread(): void {
    const md = markdownSourceMod;
    if (!editor || editor.isDestroyed || !md) return;
    source = md.sourceOf(blocksOf(editor), namesOf(editor));
    text = source.text;
    problem = undefined;
    area?.focus();
  }

  async function toRich(): Promise<void> {
    openingSource += 1;
    if (!commit()) return;
    mode = 'rich';
    source = undefined;
    await tick();
    editor?.commands.focus();
  }

  function switched(event: KeyboardEvent): void {
    if (!offered || event.code !== 'KeyM' || !event.shiftKey || !(event.metaKey || event.ctrlKey)) {
      return;
    }
    event.preventDefault();
    void (mode === 'rich' ? toSource() : toRich());
  }

  /** Indents or outdents the lines the selection is on. */
  function indent(outdent: boolean): void {
    const field = area;
    if (!field) return;
    const { selectionStart: start, selectionEnd: end } = field;
    const lineStart = text.lastIndexOf('\n', start - 1) + 1;
    if (!outdent && start === end) {
      text = `${text.slice(0, start)}${INDENT}${text.slice(end)}`;
      void tick().then(() => {
        field.setSelectionRange(start + INDENT.length, start + INDENT.length);
      });
      return;
    }
    const lines = text.slice(lineStart, end).split('\n');
    const moved = lines.map((line) => (outdent ? line.replace(/^ {1,2}/, '') : `${INDENT}${line}`));
    const block = moved.join('\n');
    text = `${text.slice(0, lineStart)}${block}${text.slice(end)}`;
    const shift = (moved[0]?.length ?? 0) - (lines[0]?.length ?? 0);
    void tick().then(() => {
      field.setSelectionRange(Math.max(lineStart, start + shift), lineStart + block.length);
    });
  }

  function keyed(event: KeyboardEvent): void {
    if (event.key === 'Escape') {
      if (!tabMoves) {
        tabMoves = true;
        event.stopPropagation();
      }
      return;
    }
    if ((event.metaKey || event.ctrlKey) && !event.shiftKey && event.key.toLowerCase() === 's') {
      event.preventDefault();
      event.stopPropagation();
      if (commit() && source) text = source.text;
      return;
    }
    if (event.key === 'Tab' && !tabMoves && !event.altKey && !event.metaKey && !event.ctrlKey) {
      event.preventDefault();
      indent(event.shiftKey);
      return;
    }
    if (event.key !== 'Shift') tabMoves = false;
  }

  // Closing the window with text not yet in the body asks first.
  $effect(() => {
    if (!dirty) return;
    return on(window, 'beforeunload', (event: BeforeUnloadEvent) => {
      event.preventDefault();
    });
  });

  // If editing is revoked while in source mode, return cleanly to rich view so focus is never trapped.
  $effect(() => {
    if (!enabled && mode === 'source') {
      openingSource += 1;
      mode = 'rich';
      source = undefined;
      problem = undefined;
      tabMoves = false;
    }
  });

  // Suggesting starts with the text shown: what it changed was written while editing, and
  // goes in as that edit; where it cannot, it stays to be fixed, and goes in suggested.
  $effect(() => {
    if (!suggesting || mode !== 'source') return;
    untrack(() => {
      if (!commit(true)) return;
      openingSource += 1;
      mode = 'rich';
      source = undefined;
    });
  });

  // Leaving the page or the card with text not yet in the body puts it in first: the
  // store leaves the room before this goes away (another page shown, the card closed).
  $effect(() => {
    if (mode !== 'source' || !leaving) return;
    return leaving(
      () => {
        if (dirty) commit();
      },
      () => dirty,
    );
  });

  // Where this goes and the room stays, the same: a pre-effect is torn down before the
  // editor it holds (`children`), which is made after it.
  $effect.pre(() => () => {
    if (dirty) commit();
  });

  // Hand the mode switch to the enclosing review bar when one is mounted so both share one row.
  $effect(() => footerHost?.mount(modeSwitch));
</script>

{#snippet modeSwitch()}
  {#if offered && editor}
    <div
      class={['switch', hosted && 'inline-switch']}
      role="group"
      aria-label={m.editor_source_mode()}
    >
      {#each [['rich', m.editor_source_rich()], ['source', m.editor_source_markdown()]] as const as [name, label] (name)}
        <button
          type="button"
          class="choice"
          aria-pressed={mode === name}
          aria-keyshortcuts="Meta+Shift+M Control+Shift+M"
          data-testid="body-mode-{name}"
          onpointerenter={name === 'source' ? () => void loadMarkdownSource() : undefined}
          onfocus={name === 'source' ? () => void loadMarkdownSource() : undefined}
          onkeydown={hosted ? switched : undefined}
          onclick={() => void (name === 'source' ? toSource() : toRich())}
        >
          {label}
        </button>
      {/each}
    </div>
  {/if}
{/snippet}

<div class="source-host" role="presentation" onkeydowncapture={switched}>
  {#if mode === 'source'}
    {#if problem}
      <p class="problem" role="alert">
        {problem === 'conflict' ? m.editor_source_conflict() : m.editor_source_invalid()}
        <button type="button" class="reread" data-testid="markdown-source-reread" onclick={reread}>
          {m.editor_source_reread()}
        </button>
      </p>
    {/if}
    <textarea
      bind:this={area}
      bind:value={text}
      class="source"
      spellcheck="false"
      aria-label={m.editor_source_label()}
      aria-describedby="{uid}-hint"
      data-testid="markdown-source"
      {@attach (element: HTMLTextAreaElement) => on(element, 'keydown', keyed)}
      onfocus={() => {
        tabMoves = false;
      }}
      rows={Math.min(40, Math.max(8, text.split('\n').length + 1))}></textarea>
    <p class="hint" id="{uid}-hint">{m.editor_source_hint()}</p>
  {/if}
  <div hidden={mode === 'source'}>
    {@render children()}
  </div>
  <!-- Below the body: the body starts where it does without the switch, and nothing moves when the editor arrives. -->
  {#if !hosted}
    {@render modeSwitch()}
  {/if}
</div>

<style>
  .switch {
    display: flex;
    flex-wrap: nowrap;
    justify-content: flex-end;
    gap: 0.25rem;
    margin-block-start: 0.5rem;
  }
  .inline-switch {
    margin-block-start: 0;
    min-width: 0;
  }
  .choice {
    min-height: 2rem;
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    padding: 0 0.625rem;
    font-size: 0.75rem;
    font-weight: 500;
    white-space: nowrap;
    color: var(--muted-foreground);
  }
  .choice[aria-pressed='true'] {
    border-color: var(--border);
    background: var(--muted);
    color: var(--foreground);
  }
  .choice:hover {
    color: var(--foreground);
  }
  .choice:focus-visible,
  .source:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  @media (pointer: coarse) {
    .choice {
      min-height: 2.75rem;
    }
  }
  @container (max-width: 30rem) {
    .inline-switch {
      gap: 0.125rem;
    }
    .inline-switch .choice {
      padding: 0 0.25rem;
      font-size: 0.75rem;
    }
  }
  .source {
    display: block;
    width: 100%;
    max-width: 100%;
    resize: vertical;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    background: var(--background);
    padding: 0.75rem;
    font-family: var(--font-mono-stack);
    font-size: 0.875rem;
    line-height: 1.6;
    tab-size: 2;
  }
  @media (pointer: coarse) {
    .source {
      font-size: 1rem;
    }
  }
  .hint,
  .problem {
    margin: 0.25rem 0 0;
    font-size: 0.75rem;
    color: var(--muted-foreground);
  }
  .reread {
    margin-inline-start: 0.25rem;
    min-height: 2rem;
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  .problem {
    margin: 0 0 0.25rem;
    color: var(--destructive);
  }
</style>
