<!-- fvoci: centred above the on-screen keyboard (`--keyboard`), bounded to viewport gutters, and wired to `useDialogFocus` for triggerless focus restoration. -->
<script lang="ts">
	import { AlertDialog as AlertDialogPrimitive } from "bits-ui";
	import { useDialogFocus } from "$lib/layout/dialog-focus.svelte.ts";
	import { cn, type WithoutChild, type WithoutChildrenOrChild } from "$lib/utils.js";
	import AlertDialogOverlay from "./alert-dialog-overlay.svelte";
	import AlertDialogPortal from "./alert-dialog-portal.svelte";
	import type { ComponentProps } from "svelte";

	let {
		ref = $bindable(null),
		class: className,
		size = "default",
		portalProps,
		onCloseAutoFocus,
		...restProps
	}: WithoutChild<AlertDialogPrimitive.ContentProps> & {
		size?: "default" | "sm";
		portalProps?: WithoutChildrenOrChild<ComponentProps<typeof AlertDialogPortal>>;
	} = $props();

	const dialogFocus = useDialogFocus();
	$effect(() => {
		dialogFocus?.bindSurface(ref);
	});
</script>

<AlertDialogPortal {...portalProps}>
	<AlertDialogOverlay />
	<AlertDialogPrimitive.Content
		bind:ref
		data-slot="alert-dialog-content"
		data-size={size}
		onCloseAutoFocus={(event) => {
			onCloseAutoFocus?.(event);
			dialogFocus?.restore(event, ref);
		}}
		class={cn(
			"data-open:animate-in data-closed:animate-out data-closed:fade-out-0 data-open:fade-in-0 data-closed:zoom-out-95 data-open:zoom-in-95 data-closed:pointer-events-none bg-popover text-popover-foreground ring-foreground/10 gap-4 rounded-xl p-4 ring-1 duration-100 max-w-[calc(100%_-_2rem)] data-[size=sm]:max-w-xs data-[size=default]:sm:max-w-md group/alert-dialog-content fixed top-[calc((100dvh-var(--keyboard))/2)] left-1/2 z-50 grid w-full -translate-x-1/2 -translate-y-1/2 outline-none",
			className
		)}
		{...restProps}
	/>
</AlertDialogPortal>
