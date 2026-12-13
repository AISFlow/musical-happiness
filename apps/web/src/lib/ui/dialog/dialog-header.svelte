<!-- fvoci: shrink-0 preserves sticky/pinned header rhythm inside scrollable flex dialogs. -->
<script lang="ts">
	import { cn, type WithElementRef } from "$lib/utils.js";
	import type { HTMLAttributes } from "svelte/elements";

	let {
		ref = $bindable(null),
		class: className,
		children,
		...restProps
	}: WithElementRef<HTMLAttributes<HTMLDivElement>> = $props();
</script>

<div
	bind:this={ref}
	data-slot="dialog-header"
	class={cn("gap-2 flex shrink-0 flex-col", className)}
	{...restProps}
>
	{@render children?.()}
</div>
