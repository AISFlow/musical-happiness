<!--
  Where the studios a body's `/` opens are drawn, for a page that draws
  bodies (`BodyStudios`): each fetched only when it first opens, and none
  mounted where the secret accounting data module is off (`secret`).
-->
<script lang="ts">
  import AcademicStudioHost from '$lib/features/academic/AcademicStudioHost.svelte';
  import FilingCompareHost from '$lib/features/filing-compare/FilingCompareHost.svelte';

  import type { BodyStudios } from './body-studios.ts';

  interface Props {
    studios: BodyStudios;
    /** Whether the workspace's organization has the module on. */
    secret: boolean;
  }

  let { studios, secret }: Props = $props();

  $effect(() => {
    if (!secret) {
      studios.academic.open = false;
      studios.filing.open = false;
    }
  });
</script>

{#if !import.meta.env.STORYBOOK && secret}
  <AcademicStudioHost opener={studios.academic} />
  <FilingCompareHost opener={studios.filing} />
{/if}
