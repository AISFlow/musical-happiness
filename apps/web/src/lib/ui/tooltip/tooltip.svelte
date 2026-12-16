<script lang="ts" generics="T = never">
	import { Tooltip as TooltipPrimitive } from "bits-ui";

	import TooltipProvider, { hasTooltipProvider } from "./tooltip-provider.svelte";

	let { open = $bindable(false), ...restProps }: TooltipPrimitive.RootProps<T> = $props();

	const provided = hasTooltipProvider();
</script>

{#if provided}
	<TooltipPrimitive.Root bind:open {...restProps} />
{:else}
	<TooltipProvider>
		<TooltipPrimitive.Root bind:open {...restProps} />
	</TooltipProvider>
{/if}
