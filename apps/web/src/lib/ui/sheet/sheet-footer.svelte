<!-- fvoci: shrink-0 keeps sheet footers pinned below scrollable body content. -->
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
	data-slot="sheet-footer"
	class={cn("gap-2 p-4 mt-auto flex shrink-0 flex-col", className)}
	{...restProps}
>
	{@render children?.()}
</div>
