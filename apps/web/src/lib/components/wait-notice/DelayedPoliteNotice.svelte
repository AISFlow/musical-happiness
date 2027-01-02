<!--
  Tells a reader who does not see the screen that what they asked for is still waited for, once
  one wait has gone on for a while (`WAIT_TOLD_MS`): a shorter one is told to nobody. What is
  told stays until nothing is waited for any more. To the eye the control pressed shows the wait.
-->
<script lang="ts">
  interface Props {
    /** When the oldest wait under way began (`performance.now()`); undefined where there is none. */
    since: number | undefined;
    message: string;
    testId: string;
  }

  let { since, message, testId }: Props = $props();

  const WAIT_TOLD_MS = 300;

  const waiting = $derived(since !== undefined);
  let isTold = $state(false);

  // The oldest wait over before anything is told, the next one is told of in its own time.
  $effect(() => {
    if (since === undefined || isTold) return;
    const left = WAIT_TOLD_MS - (performance.now() - since);
    const timer = setTimeout(() => {
      isTold = true;
    }, left);
    return () => {
      clearTimeout(timer);
    };
  });

  $effect(() => {
    if (!waiting) return;
    return () => {
      isTold = false;
    };
  });
</script>

<!-- There before it says anything, for it to be read out. -->
<p class="sr-only" role="status" aria-live="polite" aria-atomic="true" data-testid={testId}>
  {isTold ? message : ''}
</p>
