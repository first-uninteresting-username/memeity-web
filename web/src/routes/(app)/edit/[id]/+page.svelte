<script lang="ts">
	// The layer editor. Everything it does is an API call (PLAN.md §6); the canvas shows the
	// server's compiled SVG, so what you see is what saving renders.
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import CanvasPanel from '#lib/components/editor/CanvasPanel.svelte';
	import ImagePicker from '#lib/components/editor/ImagePicker.svelte';
	import LayerList from '#lib/components/editor/LayerList.svelte';
	import Properties from '#lib/components/editor/Properties.svelte';
	import Stage from '#lib/components/editor/Stage.svelte';
	import { Editor } from '#lib/editor.svelte.js';
	import { icons } from '#lib/icons.js';
	import { api } from '#lib/api/client.js';
	import { Button, Dialog, Icon, Slider, Tabs, TextFieldOutlined, TextFieldOutlinedMultiline } from 'm3-svelte';
	import ColorField from '#lib/components/editor/ColorField.svelte';

	let ed = $state<Editor | null>(null);
	let tab = $state('layer');
	let picking = $state(false);
	let svgOpen = $state(false);
	let svgMarkup = $state("<svg viewBox='0 0 100 100'>\n  <circle cx='50' cy='50' r='40' fill='#facc15'/>\n</svg>");

	$effect(() => {
		const e = new Editor(page.params.id!);
		e.load().then((ok) => {
			if (ok) ed = e;
			else goto('/');
		});
	});

	// Selecting something shows its settings.
	$effect(() => {
		if (ed?.selected) tab = 'layer';
	});

	const shapes = [
		{ shape: 'rect', icon: icons.rect, label: 'Rectangle' },
		{ shape: 'ellipse', icon: icons.ellipse, label: 'Ellipse' },
		{ shape: 'arrow', icon: icons.arrow, label: 'Arrow' },
		{ shape: 'line', icon: icons.line, label: 'Line' }
	] as const;

	function addShape(shape: string) {
		const line = shape === 'line' || shape === 'arrow';
		ed!.addLayer({ type: 'shape', shape, fill: line ? null : '#facc15', stroke: line ? '#e11d48' : '#000000' });
	}

	async function addSvg(e: SubmitEvent) {
		e.preventDefault();
		svgOpen = false;
		await ed!.addLayer({ type: 'svg', markup: svgMarkup });
	}

	async function save(asNew: boolean) {
		const meme = await ed!.save(asNew);
		if (meme && asNew) ed!.doc!.meme_id ??= meme.id;
	}

	// Save as template: a new one, or over the template this document came from.
	let templateOpen = $state(false);
	let templateName = $state('');
	let existing = $state<{ id: string; name: string } | null>(null);

	async function openTemplate() {
		existing = null;
		templateName = ed!.doc!.title || 'Untitled template';
		templateOpen = true;
		const id = ed!.doc!.template_id;
		if (id) {
			const { data } = await api.GET('/api/v1/templates/{id}', { params: { path: { id } } });
			if (data) existing = { id: data.id, name: data.name };
		}
	}

	async function saveTemplate(over: boolean) {
		const name = templateName.trim();
		if (!name) return;
		templateOpen = false;
		await ed!.saveAsTemplate(name, over ? existing?.id : undefined);
	}
</script>

{#if ed?.doc}
	{@const doc = ed.doc}
	<header class="top-bar editor-bar">
		<Button variant="text" iconType="full" aria-label="Back to the library" title="Back" onclick={() => history.length > 1 ? history.back() : goto('/')}>
			<Icon icon={icons.back} />
		</Button>
		<h1 class="title-large title">{doc.title || 'Untitled'}</h1>
		<Button variant="text" iconType="full" aria-label="Undo" title="Undo" disabled={!doc.can_undo} onclick={() => ed!.undo()}>
			<Icon icon={icons.undo} />
		</Button>
		<Button variant="text" iconType="full" aria-label="Redo" title="Redo" disabled={!doc.can_redo} onclick={() => ed!.redo()}>
			<Icon icon={icons.redo} />
		</Button>
		<Button variant="text" iconType="full" href="{doc.render_url}?format=png" download="{doc.title || 'meme'}.png" aria-label="Download as PNG" title="Download as PNG">
			<Icon icon={icons.download} />
		</Button>
		<Button variant="text" iconType="full" aria-label="Save as template" title="Save as template" disabled={ed.busy} onclick={openTemplate}>
			<Icon icon={icons.template} />
		</Button>
		{#if doc.meme_id}
			<Button variant="outlined" disabled={ed.busy} onclick={() => save(true)}>Save copy</Button>
		{/if}
		<Button variant="filled" iconType="left" disabled={ed.busy} onclick={() => save(false)}>
			<Icon icon={icons.save} />{doc.meme_id ? 'Update' : 'Save'}
		</Button>
	</header>

	<div class="editor">
		<section class="work">
			<div class="tools" role="toolbar" aria-label="Add">
				<Button
					variant={ed.tool === 'select' ? 'tonal' : 'text'}
					iconType="full"
					aria-label="Select and move"
					title="Select and move"
					aria-pressed={ed.tool === 'select'}
					onclick={() => (ed!.tool = 'select')}><Icon icon={icons.pointer} /></Button
				>
				<Button variant="text" iconType="full" aria-label="Add text" title="Text" onclick={() => ed!.addLayer({ type: 'text', text: 'Your text here' })}>
					<Icon icon={icons.text} />
				</Button>
				{#each shapes as s (s.shape)}
					<Button variant="text" iconType="full" aria-label="Add {s.label.toLowerCase()}" title={s.label} onclick={() => addShape(s.shape)}>
						<Icon icon={s.icon} />
					</Button>
				{/each}
				<Button variant="text" iconType="full" aria-label="Add image" title="Image" onclick={() => (picking = true)}>
					<Icon icon={icons.image} />
				</Button>
				<Button variant="text" iconType="full" aria-label="Add SVG" title="SVG" onclick={() => (svgOpen = true)}>
					<Icon icon={icons.code} />
				</Button>
				<span class="sep"></span>
				<Button
					variant={ed.tool === 'pen' ? 'tonal' : 'text'}
					iconType="full"
					aria-label="Draw"
					title="Draw"
					aria-pressed={ed.tool === 'pen'}
					onclick={() => (ed!.tool = ed!.tool === 'pen' ? 'select' : 'pen')}><Icon icon={icons.draw} /></Button
				>
				<Button
					variant={ed.tool === 'eraser' ? 'tonal' : 'text'}
					iconType="full"
					aria-label="Erase drawings"
					title="Eraser (only erases drawings)"
					aria-pressed={ed.tool === 'eraser'}
					onclick={() => (ed!.tool = ed!.tool === 'eraser' ? 'select' : 'eraser')}><Icon icon={icons.eraser} /></Button
				>
			</div>
			{#if ed.tool !== 'select'}
				<div class="pen">
					{#if ed.tool === 'pen'}
						<ColorField label="Pen" value={ed.pen.color} onchange={(v) => v && (ed!.pen.color = v)} />
					{/if}
					<div class="pen-width">
						<span class="body-medium">Width</span>
						<Slider min={1} max={60} step={1} bind:value={ed.pen.width} />
					</div>
				</div>
			{/if}
			<div class="stage-wrap" style:--ratio={doc.canvas.rotation % 180 === 90 ? doc.canvas.height / doc.canvas.width : doc.canvas.width / doc.canvas.height}>
				<Stage {ed} />
			</div>
		</section>

		<aside class="side">
			<Tabs
				items={[
					{ name: 'Layer', value: 'layer' },
					{ name: 'Layers', value: 'layers' },
					{ name: 'Canvas', value: 'canvas' }
				]}
				bind:tab
			/>
			<div class="pane">
				{#if tab === 'layer'}
					<Properties {ed} />
				{:else if tab === 'layers'}
					<LayerList {ed} />
				{:else}
					<CanvasPanel {ed} />
				{/if}
			</div>
		</aside>
	</div>

	<ImagePicker bind:open={picking} onpick={(source) => ed!.addLayer({ type: 'image', source })} />

	<Dialog headline="Save as template" icon={icons.template} bind:open={templateOpen}>
		<form
			id="save-template"
			class="template-form"
			onsubmit={(e) => {
				e.preventDefault();
				saveTemplate(false);
			}}
		>
			<TextFieldOutlined label="Name" bind:value={templateName} required />
			<p class="body-small muted">
				Layers with a slot name (in the layer’s settings) are filled in when the template is used. Image slots are saved
				empty.
			</p>
		</form>
		{#snippet buttons()}
			<Button variant="text" onclick={() => (templateOpen = false)}>Cancel</Button>
			{#if existing}
				<Button variant="text" disabled={!templateName.trim()} onclick={() => saveTemplate(true)}>Update “{existing.name}”</Button>
			{/if}
			<Button form="save-template" disabled={!templateName.trim()}>{existing ? 'Save as new' : 'Save'}</Button>
		{/snippet}
	</Dialog>

	<Dialog headline="Add SVG" icon={icons.code} bind:open={svgOpen}>
		<form id="add-svg" class="svg-form" onsubmit={addSvg}>
			<TextFieldOutlinedMultiline label="SVG markup" bind:value={svgMarkup} rows={8} />
			<p class="body-small muted">Scripts, event handlers and outside links are removed.</p>
		</form>
		{#snippet buttons()}
			<Button variant="text" onclick={() => (svgOpen = false)}>Cancel</Button>
			<Button form="add-svg">Add</Button>
		{/snippet}
	</Dialog>
{/if}

<style>
	.editor-bar {
		gap: 4px;
		padding-left: 8px;
	}
	.editor-bar :global(button) {
		white-space: nowrap;
	}
	.title {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.editor {
		display: grid;
		grid-template-columns: 1fr;
		gap: 16px;
		padding: 0 16px 24px;
	}
	@media (min-width: 1000px) {
		.editor {
			grid-template-columns: minmax(0, 1fr) 360px;
			height: calc(100dvh - 64px);
		}
		.side {
			overflow-y: auto;
		}
	}
	.work {
		display: flex;
		flex-direction: column;
		gap: 8px;
		min-height: 0;
	}
	.tools {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 2px;
	}
	.sep {
		width: 1px;
		height: 24px;
		margin: 0 6px;
		background: var(--m3c-outline-variant);
	}
	.pen {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px 24px;
	}
	.pen-width {
		display: flex;
		align-items: center;
		gap: 12px;
		min-width: 240px;
		flex: 1;
	}
	.pen-width > :global(.m3-container) {
		flex: 1;
	}
	.stage-wrap {
		flex: none;
		display: grid;
		place-items: center;
		container-type: size;
		/* On narrow screens the canvas takes the width; its height follows. */
		height: min(70vh, calc((100vw - 32px) / var(--ratio)));
	}
	@media (min-width: 1000px) {
		.stage-wrap {
			flex: 1;
			height: auto;
			min-height: 0;
		}
	}
	/* Fit the canvas into the space, keeping its aspect ratio. */
	.stage-wrap > :global(.stage) {
		width: min(100cqw, 100cqh * var(--ratio));
	}
	.side {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}
	.pane {
		padding: 4px 0;
	}
	.svg-form {
		display: flex;
		flex-direction: column;
		gap: 8px;
		width: min(560px, 80vw);
		--m3v-background: var(--m3c-surface-container-high);
	}
	.svg-form > :global(.m3-container) {
		width: 100%;
	}
	.template-form {
		display: flex;
		flex-direction: column;
		gap: 8px;
		width: min(420px, 80vw);
		--m3v-background: var(--m3c-surface-container-high);
	}
	.template-form > :global(.m3-container) {
		width: 100%;
	}
	.svg-form :global(textarea) {
		font-family: var(--m3-font-mono);
	}
</style>
