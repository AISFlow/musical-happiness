<!-- fvoci: decorative placeholders default to `aria-hidden="true"` and pause pulse under `prefers-reduced-motion`. -->
<script lang="ts">
	import { cn, type WithElementRef, type WithoutChildren } from "$lib/utils.js";
	import type { HTMLAttributes } from "svelte/elements";

	let {
		ref = $bindable(null),
		class: className,
		"aria-hidden": ariaHidden = "true",
		...restProps
	}: WithoutChildren<WithElementRef<HTMLAttributes<HTMLDivElement>>> = $props();
</script>

<div
	bind:this={ref}
	data-slot="skeleton"
	aria-hidden={ariaHidden}
	class={cn("bg-muted rounded-md animate-pulse motion-reduce:animate-none", className)}
	{...restProps}
></div>
