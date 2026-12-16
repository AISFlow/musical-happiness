<!--
  Switches a collaborative body between rich text (`children`) and Markdown source (`markdown-source.ts`).
  Commits only changed blocks (`changedRange`) on switch-back, ⌘S / Ctrl+S, or leave; hidden while suggesting.
-->
<script lang="ts" module>
  import { loadModule, reloadForNewVersion, updated } from '$lib/chunk-reload.svelte.ts';
  import type * as MarkdownSource from '$lib/editor/markdown-source.ts';

  type MarkdownSourceModule = typeof MarkdownSource;
  let markdownSourceMod: MarkdownSourceModule | undefined;
  let markdownSourceInflight: Promise<MarkdownSourceModule> | undefined;

  function fetchMarkdownSource(): Promise<MarkdownSourceModule> {
    if (markdownSourceMod) return Promise.resolve(markdownSourceMod);
    markdownSourceInflight ??= import('$lib/editor/markdown-source.ts')
      .then((mod) => (markdownSourceMod = mod))
      .finally(() => {
        markdownSourceInflight = undefined;
      });
    return markdownSourceInflight;
  }

  async function prefetchMarkdownSource(): Promise<boolean> {
    if (markdownSourceMod || markdownSourceInflight) return true;
    try {
      await fetchMarkdownSource();
      return true;
    } catch {
      return false;
    }
  }
</script>

<script lang="ts">
  import type { Editor as TiptapEditor } from '@tiptap/core';
  import { tick, untrack, type Snippet } from 'svelte';
  import { on } from 'svelte/events';

  import type { AttachmentInput, AttachmentLookup } from '$lib/editor/attachments-markdown.ts';
  import { fileDetails } from '$lib/editor/files.ts';
  import type { ReferenceDrawing } from '$lib/editor/reference-chip.ts';
  import type { DocNode } from '$lib/editor/schema.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';

  import type { FooterHost } from './inline-review-bridge.svelte.ts';

  interface Props {
    editor: TiptapEditor | undefined;
    references?: ReferenceDrawing | undefined;
    /** Loads the container's uploaded files (oldest first) for CommonMark `attachments/` links. */
    loadAttachments?: (() => Promise<readonly AttachmentInput[]>) | undefined;
    enabled: boolean;
    suggesting?: boolean;
    leaving?:
      ((flush: () => void, hasDraft?: () => boolean) => (() => void) | undefined) | undefined;
    footerHost?: FooterHost | undefined;
    children: Snippet;
  }

  let {
    editor,
    references,
    loadAttachments,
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
  let source = $state.raw<MarkdownSource.Source | undefined>();
  let text = $state('');
  /** Why the text could not go into the body: Markdown it cannot hold, or others' edits to the same blocks. */
  let problem = $state<'invalid' | 'conflict' | undefined>();
  let area = $state<HTMLTextAreaElement>();
  let hostEl = $state<HTMLDivElement>();
  let switchEl = $state<HTMLDivElement>();
  let loadFailed = $state(false);
  /** After Escape, Tab moves the focus on. */
  let tabMoves = false;
  let focusAreaOnMount = false;
  let attachments: AttachmentLookup | undefined;

  const dirty = $derived(mode === 'source' && source !== undefined && text !== source.text);
  const offered = $derived(enabled && !suggesting);

  let openingSource = 0;
  let stopFocusWatch: (() => void) | undefined;

  function ownsFocus(node: Element | null): boolean {
    if (!node) return false;
    if (hostEl?.contains(node) || switchEl?.contains(node)) return true;
    return liveEditor()?.view.dom.contains(node) ?? false;
  }

  const namesOf = (shown: TiptapEditor): MarkdownSource.SourceNames => ({
    titleOf: (id) => references?.shown(id)?.title,
    canonical: (node) => shown.schema.nodeFromJSON(node).toJSON() as DocNode,
    attachments,
  });
  const blocksOf = (shown: TiptapEditor): DocNode[] => shown.getJSON().content as DocNode[];
  const liveEditor = (): TiptapEditor | undefined =>
    editor && !editor.isDestroyed ? editor : undefined;
  const loadBodyAttachments = (md: MarkdownSourceModule, shown: TiptapEditor) =>
    md.resolveAttachmentsForBlocks(loadAttachments, blocksOf(shown), fileDetails);

  async function toSource(trigger?: EventTarget | null): Promise<void> {
    if (mode === 'source') return;
    const shown = liveEditor();
    if (!shown) return;
    const token = ++openingSource;
    stopFocusWatch?.();
    const startedActive = document.activeElement;
    const hadOwnedFocus = ownsFocus(startedActive);
    const startedHere = hadOwnedFocus || (trigger instanceof Element && ownsFocus(trigger));
    const focusWatch = { left: false };
    const offFocus = on(
      document,
      'focusin',
      (event) => {
        if (!ownsFocus(event.target instanceof Element ? event.target : null))
          focusWatch.left = true;
      },
      { capture: true },
    );
    const release = (): void => {
      offFocus();
      if (stopFocusWatch === release) stopFocusWatch = undefined;
    };
    stopFocusWatch = release;
    let md: MarkdownSourceModule | undefined;
    let loadedAttachments: AttachmentLookup | undefined;
    try {
      md = await loadModule(fetchMarkdownSource, () => {
        if (token === openingSource) loadFailed = true;
      });
      if (md && token === openingSource && liveEditor() === shown && offered) {
        loadedAttachments = await loadBodyAttachments(md, shown);
      }
    } finally {
      release();
    }
    if (!md || token !== openingSource || liveEditor() !== shown || !offered) return;
    const activeNow = document.activeElement;
    const handoff =
      !focusWatch.left &&
      (hadOwnedFocus
        ? ownsFocus(activeNow)
        : startedHere && (ownsFocus(activeNow) || activeNow === startedActive));
    loadFailed = false;
    attachments = loadedAttachments;
    source = md.sourceOf(blocksOf(shown), namesOf(shown));
    text = source.text;
    problem = undefined;
    tabMoves = false;
    focusAreaOnMount = handoff;
    mode = 'source';
  }

  function commit(edited = false): boolean {
    const shown = editor;
    const md = markdownSourceMod;
    if (!shown || shown.isDestroyed || !source || !md || text === source.text) return true;
    const result = md.commitMarkdownSource(shown, source, text, namesOf(shown), edited);
    if (!result.ok) {
      problem = result.problem;
      return false;
    }
    problem = undefined;
    source = result.source;
    return true;
  }

  /** Refreshes container attachments and re-renders Markdown source unless `ifUnchangedText` diverged. */
  async function refreshSource(
    shown: TiptapEditor,
    md: MarkdownSourceModule,
    ifUnchangedText?: string,
  ): Promise<void> {
    const token = ++openingSource;
    const loaded = await loadBodyAttachments(md, shown);
    if (token !== openingSource || mode !== 'source' || liveEditor() !== shown) return;
    attachments = loaded;
    if (ifUnchangedText !== undefined && text !== ifUnchangedText) return;
    source = md.sourceOf(blocksOf(shown), namesOf(shown));
    text = source.text;
    problem = undefined;
    if (ifUnchangedText === undefined) area?.focus();
  }

  function reread(): void {
    const shown = liveEditor();
    if (shown && markdownSourceMod && mode === 'source')
      void refreshSource(shown, markdownSourceMod);
  }

  function leaveSource(): void {
    openingSource += 1;
    mode = 'rich';
    source = undefined;
    attachments = undefined;
    problem = undefined;
    tabMoves = false;
    focusAreaOnMount = false;
  }

  async function toRich(): Promise<void> {
    openingSource += 1;
    loadFailed = false;
    if (!commit()) return;
    leaveSource();
    await tick();
    editor?.commands.focus();
  }

  function switched(event: KeyboardEvent): void {
    if (!offered || event.code !== 'KeyM' || !event.shiftKey || !(event.metaKey || event.ctrlKey)) {
      return;
    }
    event.preventDefault();
    void (mode === 'rich' ? toSource(event.target) : toRich());
  }

  /** Indents or outdents the lines the selection is on. */
  function indent(outdent: boolean): void {
    const field = area;
    if (!field) return;
    const { selectionStart: start, selectionEnd: end } = field;
    let nextStart = start + INDENT.length;
    let nextEnd = nextStart;
    if (!outdent && start === end) {
      text = `${text.slice(0, start)}${INDENT}${text.slice(end)}`;
    } else {
      const lineStart = text.lastIndexOf('\n', start - 1) + 1;
      const lines = text.slice(lineStart, end).split('\n');
      const moved = lines.map((line) =>
        outdent ? line.replace(/^ {1,2}/, '') : `${INDENT}${line}`,
      );
      const block = moved.join('\n');
      text = `${text.slice(0, lineStart)}${block}${text.slice(end)}`;
      nextStart = Math.max(lineStart, start + (moved[0]?.length ?? 0) - (lines[0]?.length ?? 0));
      nextEnd = lineStart + block.length;
    }
    void tick().then(() => {
      field.setSelectionRange(nextStart, nextEnd);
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
      if (!commit() || !source) return;
      text = source.text;
      const shown = liveEditor();
      const md = markdownSourceMod;
      const missing =
        shown &&
        md?.collectAttachmentFileIds(blocksOf(shown)).some((id) => !attachments?.byId.has(id));
      if (missing && md) void refreshSource(shown, md, text);
      return;
    }
    if (event.key === 'Tab' && !tabMoves && !event.altKey && !event.metaKey && !event.ctrlKey) {
      event.preventDefault();
      indent(event.shiftKey);
      return;
    }
    if (event.key !== 'Shift') tabMoves = false;
  }

  $effect(() => {
    if (!dirty) return;
    return on(window, 'beforeunload', (event: BeforeUnloadEvent) => {
      event.preventDefault();
    });
  });
  // Revoking edit permission cancels any in-flight open and exits source mode.
  $effect(() => {
    if (!enabled) {
      openingSource += 1;
      loadFailed = false;
      if (mode === 'source') leaveSource();
    }
  });
  // Suggesting starts with the text shown: commit pending edits as direct edits, or keep invalid text to fix.
  $effect(() => {
    if (!suggesting) return;
    loadFailed = false;
    if (mode !== 'source') {
      openingSource += 1;
      return;
    }
    untrack(() => {
      if (commit(true)) leaveSource();
    });
  });
  // Flush uncommitted source edits before leaving the room or unmounting.
  $effect(() => {
    if (mode !== 'source' || !leaving) return;
    return leaving(
      () => {
        if (dirty) commit();
      },
      () => dirty,
    );
  });
  $effect.pre(() => () => {
    openingSource += 1;
    stopFocusWatch?.();
    if (dirty) commit();
  });
  $effect(() => footerHost?.mount(modeSwitch));
</script>

{#snippet modeSwitch()}
  {#if offered && editor}
    <div
      bind:this={switchEl}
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
          onpointerenter={name === 'source' ? () => void prefetchMarkdownSource() : undefined}
          onfocus={name === 'source' ? () => void prefetchMarkdownSource() : undefined}
          onkeydown={hosted ? switched : undefined}
          onclick={(event) => void (name === 'source' ? toSource(event.currentTarget) : toRich())}
        >
          {label}
        </button>
      {/each}
    </div>
  {/if}
{/snippet}

<div bind:this={hostEl} class="source-host" role="presentation" onkeydowncapture={switched}>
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
      {@attach (element: HTMLTextAreaElement) => {
        untrack(() => {
          if (!focusAreaOnMount) return;
          focusAreaOnMount = false;
          const activeAfter = document.activeElement;
          if (ownsFocus(activeAfter) || activeAfter === null || activeAfter === document.body) {
            element.focus();
          }
        });
        return on(element, 'keydown', keyed);
      }}
      onfocus={() => {
        tabMoves = false;
      }}
      rows={Math.min(40, Math.max(8, text.split('\n').length + 1))}></textarea>
    <p class="hint" id="{uid}-hint">{m.editor_source_hint()}</p>
  {/if}
  <div hidden={mode === 'source'}>
    {@render children()}
  </div>
  {#if loadFailed && mode === 'rich'}
    <p class="problem" role="alert" data-testid="markdown-source-load-error">
      {updated.current ? m.app_new_version() : m.app_problem_load()}
      <button
        type="button"
        class="reread"
        data-testid="markdown-source-retry"
        onclick={(event) => {
          if (updated.current) void reloadForNewVersion();
          else void toSource(event.currentTarget);
        }}
      >
        {updated.current ? m.app_reload() : m.app_retry()}
      </button>
    </p>
  {/if}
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
