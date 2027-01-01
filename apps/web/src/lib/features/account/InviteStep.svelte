<!--
  An invitation that one press goes on with: who invites and where to, a line
  on what the press does, what came of the last one, and the button. The page
  of an invitation shows it for the way through single sign-on and for whoever
  is signed in already.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { InvitationPreview } from '$lib/state/backend.ts';
  import { Button } from '$lib/ui/button/index.js';

  import InviteSummary from './InviteSummary.svelte';

  interface Props {
    found: InvitationPreview;
    /** What the press does. */
    hint: string;
    /**
     * What came of the last press. Empty words keep the live region in the page for those to
     * come: one that appears with its words is often not read.
     */
    problem: string | undefined;
    /** The press is under way: the button waits, and says so. */
    working: boolean;
    label: string;
    onGo: () => void;
    testId?: string | undefined;
    buttonTestId: string;
  }

  let { found, hint, problem, working, label, onGo, testId, buttonTestId }: Props = $props();
</script>

<div class="grid gap-4 text-center" data-testid={testId}>
  <InviteSummary {found} />
  <p class="text-sm text-muted-foreground">{hint}</p>
  {#if problem !== undefined}
    <p class="text-sm text-destructive empty:hidden" role="alert">{problem}</p>
  {/if}
  <Button class="roomy:min-h-touch" disabled={working} onclick={onGo} data-testid={buttonTestId}>
    {working ? m.account_working() : label}
  </Button>
</div>
