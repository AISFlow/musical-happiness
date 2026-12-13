<!--
  Asks before the reader leaves a board or a wiki they are a member of but did
  not make, and says what follows: a private one is gone from their sidebar
  until an admin adds them again, an open one waits there to be joined. The
  dialog stays open while the server answers; what it refuses (its last admin
  cannot leave) is said in it, and nothing else changes.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { provideDialogFocus } from '$lib/layout/dialog-focus.svelte.ts';
  import type { Container } from '$lib/logic/wire.ts';
  import { isBackendError } from '$lib/state/problems.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import * as AlertDialog from '$lib/ui/alert-dialog/index.js';
  import { Button } from '$lib/ui/button/index.js';

  import { shownTitle } from './shown-title.ts';

  interface Props {
    open: boolean;
    workspace: Workspace;
    container: Container | undefined;
    /** The reader is no member of `container` any more. */
    onLeft: (container: Container) => void;
  }

  let { open = $bindable(), workspace, container, onLeft }: Props = $props();

  let leaving = $state(false);
  const resetProblem = (_key: string): string => '';
  const problemKey = $derived(`${open ? '1' : '0'}\u0000${container?.id ?? ''}`);
  let problem = $derived(resetProblem(problemKey));
  let content = $state<HTMLElement | null>(null);
  const dialogFocus = provideDialogFocus(() => open);
  $effect(() => {
    dialogFocus.bindSurface(content);
  });

  const wiki = $derived(container?.kind === 'wiki');

  function refusal(error: unknown): string {
    if (!isBackendError(error)) return m.app_problem_network();
    if (error.reason === 'last_admin') {
      return wiki ? m.shell_leave_last_admin_wiki() : m.shell_leave_last_admin_board();
    }
    if (error.status === 403 || error.status === 404) return m.shell_leave_gone();
    return m.shell_leave_failed();
  }

  async function leave(): Promise<void> {
    if (!container || leaving) return;
    const asked = container;
    leaving = true;
    problem = '';
    try {
      await workspace.leaveContainer(asked.id);
      open = false;
      onLeft(asked);
    } catch (error) {
      problem = refusal(error);
    } finally {
      leaving = false;
    }
  }
</script>

<AlertDialog.Root
  bind:open={
    () => open,
    (next: boolean) => {
      if (leaving) return;
      open = next;
      if (next) problem = '';
    }
  }
>
  <AlertDialog.Content
    bind:ref={content}
    data-testid="leave-container-dialog"
    onCloseAutoFocus={(event: Event) => {
      dialogFocus.restore(event, content);
    }}
  >
    <AlertDialog.Header>
      <AlertDialog.Title>
        {m.shell_leave_title({ title: container ? shownTitle(container) : '' })}
      </AlertDialog.Title>
      <AlertDialog.Description>
        {wiki ? m.shell_leave_info_wiki() : m.shell_leave_info_board()}
      </AlertDialog.Description>
    </AlertDialog.Header>
    {#if problem}
      <p class="text-sm text-destructive" role="alert" data-testid="leave-container-problem">
        {problem}
      </p>
    {/if}
    <AlertDialog.Footer>
      <AlertDialog.Cancel class="roomy:min-h-touch" disabled={leaving}>
        {m.shared_cancel()}
      </AlertDialog.Cancel>
      <Button
        variant="destructive"
        class="roomy:min-h-touch"
        disabled={leaving || !container}
        data-testid="leave-container-confirm"
        onclick={() => void leave()}
      >
        {m.shell_leave_confirm()}
      </Button>
    </AlertDialog.Footer>
  </AlertDialog.Content>
</AlertDialog.Root>
