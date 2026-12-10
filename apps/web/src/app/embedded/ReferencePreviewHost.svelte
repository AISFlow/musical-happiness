<!--
  The previews of the references in the bodies on screen (reference-preview.ts
  opens and closes them): what a reference names, read for the reader as a
  transclusion of it is (`Transcluded`), drawn by ReferencePreviewPopover.svelte,
  fetched when the first one opens. What the reader may not see (a reference
  that names nothing, one in the trash, of a container not theirs, a diary's
  entry, a view) opens none, and says nothing of why. What was read is kept a
  little while, so that going over a reference again shows it at once.
  Set while the workspace's pane is shown.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const popoverChunk = new LazyChunk(
    () => import('$lib/components/reference-preview/ReferencePreviewPopover.svelte'),
  );
</script>

<script lang="ts">
  import { onMount, untrack } from 'svelte';

  import { watchPreviewIntent } from '$lib/editor/reference-preview.ts';
  import {
    headingsOf,
    PREVIEW_LETTERS,
    previewText,
    type BodyHeading,
  } from '$lib/editor/transclusion-parts.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
  import type { LinkedBlock } from '$lib/state/references.ts';
  import { acquireTranscluded, type TranscludedLease } from '$lib/state/transcluded.svelte.ts';
  import { mentionedIn } from '$lib/state/user-names.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  let { workspace }: { workspace: Workspace } = $props();

  /** How long what was read of a reference is shown again without reading it, in milliseconds. */
  const KEPT_MS = 30_000;
  const POPOVER_ID = 'reference-preview';

  interface Read {
    title: string;
    icon: string;
    path: string[];
    headings: BodyHeading[];
    text: string;
  }

  let shown = $state.raw<(Read & { id: string; key: string; rect: DOMRect }) | undefined>(
    undefined,
  );
  /** The reading asked last: an answer to another is dropped. */
  let asking: TranscludedLease | undefined;
  /** Monotonic token for `show()` / `hide()` ordering, guarding cache-hit microtasks. */
  let turn = 0;
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- a cache of answers, never drawn
  const kept = new Map<string, { read: Read; at: number }>();
  let described: HTMLElement | undefined;

  const mentionLabel = (userId: string): string =>
    workspace.userName(userId) ?? m['centerPanel.unknown-user']();

  function kindOf(block: LinkedBlock): string {
    if (block.kind === 'page') return m.editor_reference_page();
    if (block.kind === 'unit') return m.editor_reference_unit();
    if (block.kind === 'journal_entry') return m.editor_reference_journal_entry();
    return m.editor_preview_card();
  }

  const activeWorkspace = (): { id: string | undefined; ready: boolean } => ({
    id: workspace.info?.id,
    ready: workspace.entered === 'ready',
  });

  async function readOf(id: string): Promise<{ key: string; read: Read } | undefined> {
    const start = activeWorkspace();
    if (!start.id || !start.ready) return undefined;
    const workspaceId = start.id;
    const key = `${workspaceId}/${id}`;
    const titles = referenceTitles(workspace);
    const live = titles.of(id);
    if (live === null) {
      kept.delete(key);
      return undefined;
    }
    const hit = kept.get(key);
    if (hit && live !== undefined && Date.now() - hit.at < KEPT_MS) {
      return { key, read: hit.read };
    }
    const lease = acquireTranscluded(workspace, id);
    asking?.release();
    asking = lease;
    await lease.ensure();
    const state = lease.read.state;
    lease.release();
    if (asking === lease) asking = undefined;
    const afterRead = activeWorkspace();
    if (afterRead.id !== workspaceId || !afterRead.ready) return undefined;
    if (state.status !== 'shown') {
      kept.delete(key);
      return undefined;
    }
    const users = mentionedIn(state.body);
    if (users.length > 0) await workspace.learnUsers(users);
    const afterUsers = activeWorkspace();
    if (afterUsers.id !== workspaceId || !afterUsers.ready) return undefined;
    if (titles.of(id) === null) {
      kept.delete(key);
      return undefined;
    }
    const where = workspace.containers.find((each) => each.id === state.block.containerId);
    const read: Read = {
      title: state.block.title || m.editor_reference_untitled(),
      icon: state.block.icon,
      path: [where?.title ?? '', kindOf(state.block)].filter((part) => part !== ''),
      headings: headingsOf(state.body, mentionLabel),
      text: previewText(state.body, PREVIEW_LETTERS, mentionLabel),
    };
    kept.set(key, { read, at: Date.now() });
    return { key, read };
  }

  function clearShown(): void {
    asking?.release();
    asking = undefined;
    shown = undefined;
    described?.removeAttribute('aria-describedby');
    described = undefined;
  }

  async function show(anchor: HTMLElement, id: string): Promise<void> {
    if (anchor.dataset.state === 'unseen') return;
    const mine = ++turn;
    popoverChunk.load();
    const loaded = await readOf(id);
    if (mine !== turn || !loaded || !anchor.isConnected || anchor.dataset.state === 'unseen') {
      return;
    }
    clearShown();
    shown = { ...loaded.read, id, key: loaded.key, rect: anchor.getBoundingClientRect() };
    // The reference is what it describes, for whoever reads the screen aloud.
    const link = anchor.querySelector('a') ?? anchor;
    link.setAttribute('aria-describedby', POPOVER_ID);
    described = link;
  }

  function hide(): void {
    turn += 1;
    clearShown();
  }

  // Clear preview cache and dismiss popover on workspace switch, exit, or personal-space lock.
  $effect(() => {
    const current = activeWorkspace();
    if (current.id === '' && !current.ready) {
      /* track both workspace ID and readiness */
    }
    untrack(() => {
      kept.clear();
      hide();
    });
  });

  // Immediately dismiss and purge if the currently shown reference is revoked or deleted.
  $effect(() => {
    const current = shown;
    if (!current) return;
    if (referenceTitles(workspace).of(current.id) === null) {
      untrack(() => {
        kept.delete(current.key);
        hide();
      });
    }
  });

  onMount(() => {
    const stop = watchPreviewIntent(document.body, {
      show: (anchor, id) => void show(anchor, id),
      hide,
    });
    return () => {
      stop();
      kept.clear();
      hide();
    };
  });
</script>

{#if shown && popoverChunk.value}
  {@const Popover = popoverChunk.value}
  <Popover
    title={shown.title}
    icon={shown.icon}
    path={shown.path}
    headings={shown.headings}
    text={shown.text}
    rect={shown.rect}
    id={POPOVER_ID}
  />
{/if}
