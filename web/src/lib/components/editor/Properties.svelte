<script lang="ts">
	// Settings of the selected layer. Text is sent as you type (debounced); everything else
	// on change. All values come back from the server, which also wraps text.
	import type { Editor } from '#lib/editor.svelte.js';
	import { icons } from '#lib/icons.js';
	import { Button, Icon, SelectOutlined, Slider, TextFieldOutlined, TextFieldOutlinedMultiline } from 'm3-svelte';
	import ColorField from './ColorField.svelte';
	import ImagePicker from './ImagePicker.svelte';

	let { ed }: { ed: Editor } = $props();

	// The selected layer, loosely typed: each kind has its own fields.
	// eslint-disable-next-line @typescript-eslint/no-explicit-any
	const l = $derived(ed.layer as any);

	// Local copies for typing, reset when another layer is selected.
	let text = $state('');
	let markup = $state('');
	let name = $state('');
	let slot = $state('');
	let picking = $state(false);
	let shownFor = '';
	$effect(() => {
		if (!l || l.id === shownFor) return;
		shownFor = l.id;
		text = l.text ?? '';
		markup = l.markup ?? '';
		name = l.name ?? '';
		slot = l.slot ?? '';
	});

	async function setSlot() {
		const value = slot.trim() || null;
		if (value === (l.slot ?? null)) return;
		await patch({ slot: value });
		// Shows what the server kept (it refuses invalid names).
		slot = (ed.layer as { slot?: string | null } | undefined)?.slot ?? '';
	}

	const patch = (p: Record<string, unknown>) => ed.patchLayer(l.id, p);
	const num = (e: Event) => Number((e.target as HTMLInputElement).value);

	const shapes = [
		{ text: 'Rectangle', value: 'rect' },
		{ text: 'Ellipse', value: 'ellipse' },
		{ text: 'Line', value: 'line' },
		{ text: 'Arrow', value: 'arrow' }
	];
	const aligns = [
		{ text: 'Left', value: 'left' },
		{ text: 'Center', value: 'center' },
		{ text: 'Right', value: 'right' }
	];

	async function remove() {
		const id = l.id;
		ed.selected = null;
		await ed.deleteLayer(id);
	}

	function fitToCanvas() {
		const c = ed.doc!.canvas;
		const t = l.transform;
		const k = Math.min(c.width / t.width, c.height / t.height);
		patch({ transform: { x: (c.width - t.width * k) / 2, y: (c.height - t.height * k) / 2, width: t.width * k, height: t.height * k, rotation: 0 } });
	}
</script>

{#if l}
	<div class="props">
		<TextFieldOutlined label="Name" bind:value={name} onchange={() => name.trim() && patch({ name: name.trim() })} />

		{#if l.type === 'text'}
			<TextFieldOutlinedMultiline
				label="Text"
				bind:value={text}
				oninput={() => {
					// A name that was made from the text follows it.
					const auto = name === [...(l.text ?? '')].slice(0, 30).join('');
					if (auto) name = [...text].slice(0, 30).join('');
					ed.patchLayerSoon(l.id, auto ? { text, name: name || 'Text' } : { text });
				}}
			/>
			<div class="row">
				<span class="body-medium">Size</span>
				<Slider min={8} max={300} step={1} value={l.size} onchange={(e: Event) => patch({ size: num(e) })} />
			</div>
			<ColorField label="Fill" value={l.fill} onchange={(v) => v && patch({ fill: v })} />
			<ColorField label="Outline" value={l.stroke} optional onchange={(v) => patch({ stroke: v })} />
			{#if l.stroke}
				<div class="row">
					<span class="body-medium">Outline width</span>
					<Slider
						min={0}
						max={25}
						step={1}
						value={Math.round(l.stroke_width * 100)}
						format={(n) => `${n}%`}
						onchange={(e: Event) => patch({ stroke_width: num(e) / 100 })}
					/>
				</div>
			{/if}
			<div class="row">
				<SelectOutlined label="Align" options={aligns} value={l.align} onchange={(e) => patch({ align: (e.target as HTMLSelectElement).value })} />
				<Button variant={l.uppercase ? 'tonal' : 'outlined'} onclick={() => patch({ uppercase: !l.uppercase })} aria-pressed={l.uppercase}>
					ABC
				</Button>
			</div>
		{:else if l.type === 'shape'}
			<SelectOutlined label="Shape" options={shapes} value={l.shape} onchange={(e) => patch({ shape: (e.target as HTMLSelectElement).value })} />
			{#if l.shape === 'rect' || l.shape === 'ellipse'}
				<ColorField label="Fill" value={l.fill} optional onchange={(v) => patch({ fill: v })} />
			{/if}
			<ColorField label={l.shape === 'line' || l.shape === 'arrow' ? 'Color' : 'Outline'} value={l.stroke} optional={l.shape === 'rect' || l.shape === 'ellipse'} onchange={(v) => patch({ stroke: v })} />
			<div class="row">
				<span class="body-medium">Line width</span>
				<Slider min={0} max={60} step={1} value={l.stroke_width} onchange={(e: Event) => patch({ stroke_width: num(e) })} />
			</div>
			{#if l.shape === 'rect'}
				<div class="row">
					<span class="body-medium">Corners</span>
					<Slider min={0} max={200} step={1} value={l.corner_radius} onchange={(e: Event) => patch({ corner_radius: num(e) })} />
				</div>
			{/if}
		{:else if l.type === 'drawing'}
			<p class="body-medium muted">
				Draw with the pen to add strokes to this layer; the eraser only removes strokes of drawings.
			</p>
			<Button variant="text" onclick={() => patch({ strokes: [], erase: [] })}>Clear drawing</Button>
		{:else if l.type === 'svg'}
			<TextFieldOutlinedMultiline label="SVG markup" bind:value={markup} />
			<div>
				<Button variant="tonal" disabled={markup === l.markup} onclick={() => patch({ markup })}>Apply</Button>
			</div>
			<p class="body-small muted">Scripts, event handlers and outside links are removed.</p>
		{:else if l.type === 'image'}
			{#if l.source}
				<Button variant="text" iconType="left" onclick={fitToCanvas}><Icon icon={icons.newImage} />Fit to canvas</Button>
			{:else}
				<p class="body-medium muted">An empty slot. Choose a picture to fill it.</p>
				<div><Button variant="tonal" iconType="left" onclick={() => (picking = true)}><Icon icon={icons.image} />Choose picture</Button></div>
			{/if}
		{/if}

		{#if l.type === 'text' || l.type === 'image'}
			<TextFieldOutlined label="Template slot" bind:value={slot} onchange={setSlot} />
			<p class="body-small muted slot-hint">
				Name this layer to fill it in when the document is used as a template (letters, digits, - and _).
			</p>
		{/if}

		<div class="row">
			<span class="body-medium">Opacity</span>
			<Slider min={0} max={100} step={1} value={Math.round(l.opacity * 100)} format={(n) => `${n}%`} onchange={(e: Event) => patch({ opacity: num(e) / 100 })} />
		</div>
		<div class="row">
			<span class="body-medium">Rotation</span>
			<Slider min={-180} max={180} step={1} value={l.transform?.rotation ?? 0} format={(n) => `${n}°`} onchange={(e: Event) => patch({ transform: { rotation: num(e) } })} />
		</div>
		<div class="danger">
			<Button variant="text" iconType="left" onclick={remove}><Icon icon={icons.delete} />Delete layer</Button>
		</div>
	</div>
	<ImagePicker bind:open={picking} onpick={(source) => patch({ source })} />
{:else}
	<p class="body-medium muted hint">Select a layer on the canvas or in the list to change it.</p>
{/if}

<style>
	.props {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}
	.props > :global(.m3-container) {
		width: 100%;
	}
	.row {
		display: flex;
		align-items: center;
		gap: 12px;
		min-height: 48px;
	}
	.row > span {
		width: 104px;
		flex-shrink: 0;
	}
	.row > :global(.m3-container) {
		flex: 1;
		min-width: 0;
	}
	.danger {
		--m3c-primary: var(--m3c-error);
	}
	.hint {
		padding: 8px 0;
	}
	.slot-hint {
		margin-top: -8px;
	}
</style>
