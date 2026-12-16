import { mergeProps } from 'bits-ui';

/**
 * Merges tooltip trigger props underneath caller props so caller `id`,
 * `tabindex`, `data-state`, `role`, `type`, and `disabled` always win while
 * event handlers and attachments compose cleanly. Preserves both
 * `aria-describedby` token lists when both sides specify one.
 */
export function mergeTipProps(
	tipProps: Record<string, unknown>,
	...callerProps: (Record<string, unknown> | undefined)[]
): Record<string, unknown> {
	const merged = mergeProps(tipProps, ...callerProps);
	const describedBy: string[] = [];
	for (const source of [tipProps, ...callerProps]) {
		const value = source?.['aria-describedby'];
		if (typeof value === 'string' && value.trim() !== '') {
			describedBy.push(value.trim());
		}
	}
	if (describedBy.length > 1) {
		merged['aria-describedby'] = describedBy.join(' ');
	}
	return merged;
}
