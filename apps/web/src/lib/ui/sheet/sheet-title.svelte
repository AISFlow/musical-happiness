<!-- fvoci: pr-10 clears the close button (including roomy touch targets) on multi-line sheet titles. -->
<script lang="ts">
	import { Dialog as SheetPrimitive } from "bits-ui";
	import { cn } from "$lib/utils.js";

	let {
		ref = $bindable(null),
		class: className,
		...restProps
	}: SheetPrimitive.TitleProps = $props();
</script>

<SheetPrimitive.Title
	bind:ref
	data-slot="sheet-title"
	class={cn("text-foreground pr-10 text-base leading-snug font-medium", className)}
	{...restProps}
/>
