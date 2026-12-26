<!--
  The words around a page's name in a text, the name marked: each piece is
  drawn as text, whatever is written in it.
-->
<script lang="ts">
  interface Props {
    before: string;
    name: string;
    after: string;
    /** How many more times the text says it. */
    more?: string | undefined;
  }

  let { before, name, after, more }: Props = $props();
</script>

<p class="context" data-testid="mention-context">
  {before}<mark>{name}</mark>{after}
  {#if more}<span class="more">{more}</span>{/if}
</p>

<style>
  .context {
    margin: 0;
    font-size: 0.875rem;
    line-height: 1.375rem;
    color: var(--muted-foreground);
    overflow-wrap: anywhere;
  }
  mark {
    border-radius: var(--radius-sm);
    background: color-mix(in oklch, var(--primary) 15%, transparent);
    padding-inline: 0.125rem;
    font-weight: 600;
    color: var(--foreground);
  }
  .more {
    font-size: 0.75rem;
    white-space: nowrap;
  }
</style>
