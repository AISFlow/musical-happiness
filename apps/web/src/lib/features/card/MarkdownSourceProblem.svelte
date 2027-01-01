<!--
  What went wrong between a body and its Markdown source (MarkdownSourceEditor.svelte), with
  the one thing to do about it.
-->
<script lang="ts">
  interface Props {
    text: string;
    /** What the button says. */
    action: string;
    onAction: (pressed: HTMLElement) => void;
    testid?: string | undefined;
    actionTestid: string;
  }

  let { text, action, onAction, testid, actionTestid }: Props = $props();
</script>

<p role="alert" data-testid={testid}>
  {text}
  <button
    type="button"
    data-testid={actionTestid}
    onclick={(event) => {
      onAction(event.currentTarget);
    }}
  >
    {action}
  </button>
</p>

<style>
  p {
    margin: 0 0 0.25rem;
    font-size: 0.75rem;
    color: var(--destructive);
  }
  button {
    margin-inline-start: 0.25rem;
    min-height: 2rem;
    text-decoration: underline;
    text-underline-offset: 2px;
  }
</style>
