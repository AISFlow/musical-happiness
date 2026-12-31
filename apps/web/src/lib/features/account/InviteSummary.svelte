<!-- Who invites, and where to: the heading of an invitation that lets somebody in. -->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { InvitationPreview } from '$lib/state/backend.ts';

  let { found }: { found: InvitationPreview } = $props();

  const where = $derived({
    inviter: found.inviterName,
    workspace: found.workspaceName || m.invite_workspace_unnamed(),
  });
</script>

<h1 class="text-lg font-medium" data-testid="invite-summary">
  {#if found.containerTitle !== undefined}
    {(found.containerKind === 'wiki'
      ? m.invite_summary_wiki
      : found.containerKind === 'course'
        ? m.invite_summary_course
        : m.invite_summary_board)({
      ...where,
      board: found.containerTitle || m.invite_board_untitled(),
    })}
  {:else}
    {m.invite_summary(where)}
  {/if}
</h1>
