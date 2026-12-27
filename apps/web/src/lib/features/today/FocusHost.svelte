<!--
  Keeps the focus timer going on every page (`TimeHost`), and says there that a
  stretch is over, with the next one at a press. Where the timer itself is on
  the screen, it says so itself.
-->
<script lang="ts">
  import XIcon from '@lucide/svelte/icons/x';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';

  import type { FocusSession } from './focus-session.svelte.ts';
  import { newsText, startName } from './focus-text.ts';

  interface Props {
    session: FocusSession;
  }

  let { session }: Props = $props();

  $effect(() => session.attach());
</script>

{#if session.news?.kind === 'ended' && !session.inView}
  <div
    class="pointer-events-none fixed inset-x-0 bottom-[calc(var(--safe-bottom)+var(--keyboard)+3.5rem)] z-[60] flex justify-center px-3"
    role="status"
    aria-live="polite"
    data-testid="focus-toast"
  >
    <div
      class="pointer-events-auto flex max-w-md items-center gap-2 rounded-lg border bg-popover py-2 pr-2 pl-3 text-sm text-popover-foreground shadow-md"
    >
      <p class="min-w-0 flex-1">{newsText(session.news)}</p>
      <Button
        variant="outline"
        size="sm"
        class="shrink-0 roomy:min-h-touch"
        data-testid="focus-toast-next"
        onclick={() => {
          session.hearNews();
          void session.start();
        }}
      >
        {startName(session.state.phase)}
      </Button>
      <button
        type="button"
        class="grid size-8 shrink-0 place-items-center rounded-md hover:bg-muted roomy:size-touch"
        aria-label={m.app_problem_dismiss()}
        onclick={() => {
          session.hearNews();
        }}
      >
        <XIcon class="size-4" aria-hidden="true" />
      </button>
    </div>
  </div>
{/if}
