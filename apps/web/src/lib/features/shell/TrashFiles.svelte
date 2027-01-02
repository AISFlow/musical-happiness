<!--
  The files and folders of the trash dialog's second tab (`DavTrash`), each with what it
  says of the boards and wikis of the first. One that cannot come back says why over the
  list: its folder is in the trash, or its name is taken.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { DavTrash } from '$lib/state/trash.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import TrashDeletion from './TrashDeletion.svelte';
  import TrashListEnd from './TrashListEnd.svelte';
  import TrashRowActions from './TrashRowActions.svelte';

  interface Props {
    trash: DavTrash;
    workspace: Workspace;
    confirming: string | undefined;
    /** The list, for the dialog to find the row the focus goes to (`onRestore`). */
    list: HTMLElement | undefined;
    onRestore: (id: string) => void;
  }

  let {
    trash,
    workspace,
    confirming = $bindable(),
    list = $bindable(),
    onRestore,
  }: Props = $props();
</script>

<div class="min-h-0 flex-1 overflow-y-auto overscroll-contain">
  {#if trash.restoreProblem}
    <p class="pb-2 text-xs text-destructive" role="alert" data-testid="trash-dav-problem">
      {trash.restoreProblem === 'parent_in_trash'
        ? m.shell_trash_parent_in_trash()
        : m.shell_trash_name_conflict()}
    </p>
  {/if}
  {#if trash.items.length > 0}
    <ul class="grid gap-1" data-testid="trash-dav-items" bind:this={list}>
      {#each trash.items as item (item.id)}
        <li
          class="flex min-h-8 items-center gap-2 roomy:min-h-touch"
          data-trash-dav-item={item.name}
        >
          <span class="grid min-w-0 flex-1 gap-0.5">
            <span class="truncate font-medium">{item.name}</span>
            <span class="text-xs text-pretty text-muted-foreground">
              {#if item.below > 0}
                <span>{m.shell_trash_files_below({ count: item.below })}</span> ·
              {/if}
              <TrashDeletion {workspace} {item} />
            </span>
          </span>
          <TrashRowActions
            {trash}
            id={item.id}
            name={item.name}
            canPurge
            bind:confirming
            onRestore={() => {
              onRestore(item.id);
            }}
          />
        </li>
      {/each}
    </ul>
  {:else if trash.status === 'ready'}
    <p class="py-4 text-center text-muted-foreground" data-testid="trash-dav-empty">
      {m.shell_trash_empty()}
    </p>
  {/if}
  <TrashListEnd {trash} />
</div>
