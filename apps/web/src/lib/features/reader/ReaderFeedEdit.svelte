<!--
  A feed's name and folder, to be changed in its place in the list. What the
  server refuses is said under the fields, and what was typed stays there.
-->
<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { on } from 'svelte/events';

  import { READER } from '$lib/api/contract-bounds.ts';
  import { focusRevealed } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { ReaderFeed } from '$lib/state/reader-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import type { ReaderStore } from './reader-store.svelte.ts';

  interface Props {
    store: ReaderStore;
    feed: ReaderFeed;
    /** The form is done with: kept, or given up. */
    onDone: () => void;
  }

  let { store, feed, onDone }: Props = $props();

  const initialTitle = untrack(() => feed.title.trim());
  const initialFolder = untrack(() => feed.folder.trim());
  let title = $state(untrack(() => feed.title));
  let folder = $state(untrack(() => feed.folder));
  let problem = $state('');
  let titleInput = $state<HTMLInputElement | null>(null);

  onMount(() => {
    focusRevealed(titleInput);
  });

  function handleEscape(node: HTMLFormElement): () => void {
    return on(node, 'keydown', (event) => {
      if (event.key !== 'Escape' || event.defaultPrevented || store.busy) return;
      event.preventDefault();
      event.stopPropagation();
      onDone();
    });
  }

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const nextTitle = title.trim();
    const nextFolder = folder.trim();
    if (!nextTitle || store.busy) return;
    const patch: { title?: string; folder?: string } = {};
    if (nextTitle !== initialTitle) patch.title = nextTitle;
    if (nextFolder !== initialFolder) patch.folder = nextFolder;
    if (patch.title === undefined && patch.folder === undefined) {
      onDone();
      return;
    }
    problem = '';
    if (await store.editFeed(feed, patch)) onDone();
    else problem = store.notice;
  }
</script>

<form class="edit" onsubmit={save} {@attach handleEscape} data-testid="reader-feed-edit">
  <Input
    bind:ref={titleInput}
    bind:value={title}
    aria-label={m.reader_feed_title_label()}
    maxlength={READER.feedTitleMaxChars}
    required
    data-testid="reader-feed-edit-title"
  />
  <Input
    bind:value={folder}
    aria-label={m.reader_feed_folder_label()}
    placeholder={m.reader_feed_folder_none()}
    maxlength={READER.folderMaxChars}
    data-testid="reader-feed-edit-folder"
  />
  {#if problem}
    <p class="problem" role="alert" data-testid="reader-feed-edit-problem">{problem}</p>
  {/if}
  <div class="actions">
    <Button
      type="submit"
      size="sm"
      disabled={store.busy || !title.trim()}
      class="roomy:min-h-touch"
      data-testid="reader-feed-edit-save"
    >
      {m.reader_feed_edit_save()}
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
    gap: 0.375rem;
    padding: 0.25rem;
  }

  .actions {
    display: flex;
    gap: 0.25rem;
  }

  .problem {
    color: var(--destructive);
    font-size: 0.8125rem;
  }
</style>
