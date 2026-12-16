<script lang="ts" module>
	export { hasTooltipProvider, markTooltipProvider } from "./tooltip-group.js";
</script>

<script lang="ts">
	import { onDestroy } from "svelte";
	import { Tooltip as TooltipPrimitive } from "bits-ui";

	import { provideTooltipGroup } from "./tooltip-group.js";

	let {
		delayDuration = 200,
		skipDelayDuration = 300,
		disableHoverableContent = true,
		ignoreNonKeyboardFocus = true,
		...restProps
	}: TooltipPrimitive.ProviderProps = $props();

	const group = provideTooltipGroup({
		delayDuration: () => delayDuration,
		skipDelayDuration: () => skipDelayDuration,
		ignoreNonKeyboardFocus: () => ignoreNonKeyboardFocus,
	});
	onDestroy(() => {
		group.destroy();
	});
</script>

<TooltipPrimitive.Provider
	{delayDuration}
	{skipDelayDuration}
	{disableHoverableContent}
	{ignoreNonKeyboardFocus}
	{...restProps}
/>
