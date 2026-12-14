<!-- fvoci: the close label is a translated message, shrink-0 preserves sticky footer rhythm in flex dialogs, and the close button meets touch targets. -->
<script lang="ts">
	import { m } from "$lib/i18n/paraglide/messages.js";
	import { Dialog as DialogPrimitive } from "bits-ui";
	import { Button } from "$lib/ui/button/index.js";
	import { cn, type WithElementRef } from "$lib/utils.js";
	import type { HTMLAttributes } from "svelte/elements";

	let {
		ref = $bindable(null),
		class: className,
		children,
		showCloseButton = false,
		...restProps
	}: WithElementRef<HTMLAttributes<HTMLDivElement>> & {
		showCloseButton?: boolean;
	} = $props();
</script>

<div
	bind:this={ref}
	data-slot="dialog-footer"
	class={cn("bg-muted/50 -mx-4 -mb-4 shrink-0 rounded-b-xl border-t p-4 flex flex-col-reverse gap-2 sm:flex-row sm:justify-end", className)}
	{...restProps}
>
	{@render children?.()}
	{#if showCloseButton}
		<DialogPrimitive.Close>
			{#snippet child({ props })}
				<Button variant="outline" class="roomy:min-h-touch" {...props}>{m.ui_close()}</Button>
			{/snippet}
		</DialogPrimitive.Close>
	{/if}
</div>
