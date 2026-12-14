<!-- fvoci: pr-10 clears the close button (including roomy touch targets) and keeps normal line height on multi-line titles. -->
<script lang="ts">
	import { Dialog as DialogPrimitive } from "bits-ui";
	import { cn } from "$lib/utils.js";

	let {
		ref = $bindable(null),
		class: className,
		...restProps
	}: DialogPrimitive.TitleProps = $props();
</script>

<DialogPrimitive.Title
	bind:ref
	data-slot="dialog-title"
	class={cn("pr-10 text-base leading-snug font-medium", className)}
	{...restProps}
/>
