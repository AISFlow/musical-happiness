<!-- fvoci: wraps a trigger in a styled bottom tooltip, deferring Bits UI FloatingLayer mount until first open so large icon lists pay zero idle cost. -->
<script lang="ts">
	import { onDestroy, type Snippet } from "svelte";
	import { createAttachmentKey } from "svelte/attachments";
	import { on } from "svelte/events";

	import { getTooltipGroup } from "./tooltip-group.js";
	import Tooltip from "./tooltip.svelte";
	import TooltipContent from "./tooltip-content.svelte";

	type Side = "bottom" | "top" | "left" | "right";

	interface Props {
		text?: string | undefined;
		side?: Side;
		suppressed?: boolean;
		disabled?: boolean;
		child: Snippet<[{ props: Record<string, unknown> }]>;
	}

	let {
		text,
		side = "bottom",
		suppressed = false,
		disabled = false,
		child: callerChild,
	}: Props = $props();

	const group = getTooltipGroup();
	const contentId = $props.id();
	const attachKey = createAttachmentKey();

	let triggerEl = $state.raw<HTMLElement | null>(null);
	let open = $state(false);
	let hovering = $state(false);
	let everOpened = $state(false);
	// Snapshot the label in local state so the portaled TooltipContent (a separate Svelte root)
	// never evaluates the caller's reactive `text` getter while an ancestor `{#if}` is tearing down.
	let shownText = $state("");
	let destroyed = false;
	let hoverTimer: ReturnType<typeof setTimeout> | undefined;
	let openedViaFocus = false;
	let pointerDown = false;
	let lastPointerType: string | null = null;
	let ignoreFocusScroll = false;

	function cancelTimer(): void {
		hovering = false;
		if (hoverTimer !== undefined) {
			clearTimeout(hoverTimer);
			hoverTimer = undefined;
		}
	}

	function closeSelf(): void {
		cancelTimer();
		openedViaFocus = false;
		if (open) {
			open = false;
			group?.onClose(closeSelf);
		}
	}

	function openNow(): void {
		cancelTimer();
		if (destroyed || disabled || suppressed || !text || !triggerEl?.isConnected) return;
		shownText = text;
		everOpened = true;
		open = true;
		group?.onOpen(closeSelf);
	}

	function onpointerenter(event: PointerEvent): void {
		if (event.pointerType === "touch" || disabled || suppressed || !text) return;
		if (open) return;
		cancelTimer();
		const delay = group ? (group.isOpenDelayed ? group.delayDuration : 0) : 200;
		if (delay <= 0) {
			openNow();
		} else {
			hovering = true;
			hoverTimer = setTimeout(() => {
				hoverTimer = undefined;
				openNow();
			}, delay);
		}
	}

	function onpointerleave(): void {
		cancelTimer();
		if (!openedViaFocus) closeSelf();
	}

	function onpointerdown(event: PointerEvent): void {
		lastPointerType = event.pointerType;
		pointerDown = true;
		closeSelf();
		const doc = triggerEl?.ownerDocument ?? document;
		doc.addEventListener(
			"pointerup",
			() => {
				pointerDown = false;
			},
			{ once: true }
		);
	}

	function onpointerup(): void {
		pointerDown = false;
	}

	function onfocus(event: FocusEvent): void {
		if (destroyed || pointerDown || lastPointerType === "touch") return;
		const ignoreNonKeyboard = group ? group.ignoreNonKeyboardFocus : true;
		const target = event.currentTarget;
		if (ignoreNonKeyboard && (!(target instanceof Element) || !target.matches(":focus-visible"))) {
			return;
		}
		// Defer reading reactive props (`disabled`, `suppressed`, `text`) and opening to a
		// microtask: synchronous focus restoration inside a closing dialog/sheet unmount runs
		// inside Svelte's teardown phase, where reading a parent-owned prop can evaluate a
		// dying `{#if}` branch before this component's own `onDestroy` has flipped `destroyed`.
		queueMicrotask(() => {
			if (
				destroyed ||
				pointerDown ||
				!triggerEl?.isConnected ||
				triggerEl !== target ||
				disabled ||
				suppressed ||
				!text ||
				(triggerEl.ownerDocument.activeElement !== triggerEl &&
					!triggerEl.matches(":focus-visible"))
			) {
				return;
			}
			openedViaFocus = true;
			ignoreFocusScroll = true;
			requestAnimationFrame(() => {
				ignoreFocusScroll = false;
			});
			openNow();
		});
	}

	function onblur(): void {
		lastPointerType = null;
		closeSelf();
	}

	function onclick(): void {
		closeSelf();
	}

	const isOpen = $derived(open && !suppressed && !disabled && Boolean(text));

	// Only listen to window scroll while this tooltip is actively open (0 idle listeners).
	$effect(() => {
		if (!isOpen) return;
		return on(
			window,
			"scroll",
			(event: Event) => {
				if (ignoreFocusScroll || !triggerEl) return;
				const target = event.target;
				if ((target instanceof Element || target instanceof Document) && target.contains(triggerEl)) {
					closeSelf();
				}
			},
			{ capture: true, passive: true }
		);
	});

	// Close and cancel pending hover timers when disabled/suppressed/empty while active.
	// Short-circuits on `!open && !hovering` so idle buttons do not subscribe to `text` in user effects.
	$effect(() => {
		if (!open && !hovering) return;
		if (suppressed || disabled || !text) closeSelf();
		else if (open) shownText = text;
	});

	onDestroy(() => {
		destroyed = true;
		cancelTimer();
		group?.onClose(closeSelf);
	});

	const attachTrigger = (node: HTMLElement): (() => void) => {
		triggerEl = node;
		return () => {
			if (triggerEl === node) triggerEl = null;
		};
	};

	// Keep `tipProps` independent of `text` so trigger spreads/attachments never re-read
	// caller label expressions during ancestor `{#if}` / `{#key}` teardowns.
	const tipProps = $derived<Record<string, unknown>>({
		"aria-describedby": isOpen ? contentId : undefined,
		"data-slot": "tooltip-trigger",
		"data-state": isOpen ? "open" : "closed",
		"data-tooltip-trigger": "",
		onpointerenter,
		onpointerleave,
		onpointerdown,
		onpointerup,
		onfocus,
		onblur,
		onclick,
		[attachKey]: attachTrigger,
	});
</script>

{@render callerChild({ props: tipProps })}

{#if everOpened && triggerEl}
	<Tooltip
		bind:open={
			() => isOpen,
			(next: boolean) => {
				if (!next) closeSelf();
				else openNow();
			}
		}
		{disabled}
	>
		<TooltipContent {side} id={contentId} customAnchor={triggerEl}>{shownText}</TooltipContent>
	</Tooltip>
{/if}
