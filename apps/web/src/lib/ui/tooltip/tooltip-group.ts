import { getContext, hasContext, setContext } from 'svelte';

export interface TooltipGroupOptions {
	delayDuration: () => number;
	skipDelayDuration: () => number;
	ignoreNonKeyboardFocus: () => boolean;
}

/**
 * Lightweight shared coordinator for `<Tooltip.Tip>` instances under one
 * `<Tooltip.Provider>`: shares `skipDelayDuration` warm state and ensures only
 * one tooltip is open at a time without eagerly mounting Bits UI floating layers
 * for unhovered controls.
 */
export class TooltipGroup {
	readonly #opts: TooltipGroupOptions;
	#activeClose: (() => void) | undefined;
	#delayed = true;
	#skipTimer: ReturnType<typeof setTimeout> | undefined;

	constructor(opts: TooltipGroupOptions) {
		this.#opts = opts;
	}

	get delayDuration(): number {
		return this.#opts.delayDuration();
	}

	get ignoreNonKeyboardFocus(): boolean {
		return this.#opts.ignoreNonKeyboardFocus();
	}

	get isOpenDelayed(): boolean {
		return this.#delayed;
	}

	onOpen(closeSelf: () => void): void {
		if (this.#activeClose && this.#activeClose !== closeSelf) {
			this.#activeClose();
		}
		if (this.#skipTimer !== undefined) {
			clearTimeout(this.#skipTimer);
			this.#skipTimer = undefined;
		}
		this.#delayed = false;
		this.#activeClose = closeSelf;
	}

	onClose(closeSelf: () => void): void {
		if (this.#activeClose !== closeSelf) return;
		this.#activeClose = undefined;
		const skip = this.#opts.skipDelayDuration();
		if (skip <= 0) {
			this.#delayed = true;
			return;
		}
		this.#skipTimer = setTimeout(() => {
			this.#skipTimer = undefined;
			this.#delayed = true;
		}, skip);
	}

	destroy(): void {
		if (this.#skipTimer !== undefined) {
			clearTimeout(this.#skipTimer);
			this.#skipTimer = undefined;
		}
		this.#activeClose = undefined;
	}
}

const TOOLTIP_PROVIDER_KEY = Symbol('fvoci-tooltip-provider');

export function provideTooltipGroup(opts: TooltipGroupOptions): TooltipGroup {
	const group = new TooltipGroup(opts);
	setContext(TOOLTIP_PROVIDER_KEY, group);
	return group;
}

export function markTooltipProvider(): void {
	if (!hasContext(TOOLTIP_PROVIDER_KEY)) {
		provideTooltipGroup({
			delayDuration: () => 200,
			skipDelayDuration: () => 300,
			ignoreNonKeyboardFocus: () => true,
		});
	}
}

export function hasTooltipProvider(): boolean {
	return hasContext(TOOLTIP_PROVIDER_KEY);
}

export function getTooltipGroup(): TooltipGroup | undefined {
	return hasContext(TOOLTIP_PROVIDER_KEY)
		? getContext<TooltipGroup>(TOOLTIP_PROVIDER_KEY)
		: undefined;
}
