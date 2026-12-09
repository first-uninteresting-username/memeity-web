<script lang="ts">
	// A labelled color swatch (native picker). With `optional`, a switch turns the color off
	// (null), e.g. no outline or no fill.
	import { Switch } from 'm3-svelte';

	let {
		label,
		value,
		optional = false,
		onchange
	}: { label: string; value: string | null | undefined; optional?: boolean; onchange: (v: string | null) => void } = $props();

	// Native pickers only take #rrggbb.
	const hex = $derived(/^#[0-9a-f]{6}$/i.test(value ?? '') ? value! : /^#[0-9a-f]{3}$/i.test(value ?? '') ? `#${[...value!.slice(1)].map((c) => c + c).join('')}` : '#000000');
	let last = $state('#000000');
	$effect(() => {
		if (value) last = hex;
	});
</script>

<div class="color">
	<span class="body-medium">{label}</span>
	{#if optional}
		<label class="switch">
			<Switch checked={value != null} aria-label="{label} on" onchange={(e) => onchange((e.target as HTMLInputElement).checked ? last : null)} />
		</label>
	{/if}
	<input
		type="color"
		aria-label={label}
		value={hex}
		disabled={value == null}
		onchange={(e) => onchange((e.target as HTMLInputElement).value)}
	/>
</div>

<style>
	.color {
		display: flex;
		align-items: center;
		gap: 12px;
		min-height: 48px;
	}
	span {
		flex: 1;
	}
	.switch {
		display: flex;
	}
	input[type='color'] {
		width: 48px;
		height: 32px;
		padding: 0;
		border: 1px solid var(--m3c-outline-variant);
		border-radius: var(--m3-shape-small);
		background: none;
		cursor: pointer;
	}
	input[type='color']:disabled {
		opacity: 0.38;
		cursor: default;
	}
	input[type='color']::-webkit-color-swatch-wrapper {
		padding: 2px;
	}
	input[type='color']::-webkit-color-swatch {
		border: 0;
		border-radius: 4px;
	}
</style>
