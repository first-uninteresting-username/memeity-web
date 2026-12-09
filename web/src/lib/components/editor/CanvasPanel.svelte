<script lang="ts">
	// Canvas settings: background, size, caption bars, cropping and rotation. All of these are
	// server operations (PATCH /canvas), so agents can do the same.
	import type { Editor } from '#lib/editor.svelte.js';
	import { icons } from '#lib/icons.js';
	import { Button, Icon, TextFieldOutlined } from 'm3-svelte';
	import ColorField from './ColorField.svelte';

	let { ed }: { ed: Editor } = $props();
	const c = $derived(ed.doc!.canvas);

	let trim = $state({ top: '0', right: '0', bottom: '0', left: '0' });

	async function captionBar(where: 'top' | 'bottom') {
		const h = Math.round(c.height * 0.22);
		await ed.canvas({ extend: { [where]: h }, background: c.background ?? '#ffffff' });
		const size = Math.round(h * 0.42);
		await ed.addLayer({
			type: 'text',
			text: 'Caption',
			size,
			fill: '#000000',
			stroke: null,
			uppercase: false,
			transform: { x: c.width * 0.04, y: where === 'top' ? h * 0.15 : c.height - h + h * 0.15, width: c.width * 0.92, height: 0, rotation: 0 }
		});
	}

	async function crop() {
		const n = (s: string) => -Math.max(0, Number(s) || 0);
		await ed.canvas({ extend: { top: n(trim.top), right: n(trim.right), bottom: n(trim.bottom), left: n(trim.left) } });
		trim = { top: '0', right: '0', bottom: '0', left: '0' };
	}

	const turn = (by: number) => ed.canvas({ rotation: (c.rotation + by + 360) % 360 });
</script>

<div class="panel">
	<p class="body-medium muted">{c.width} × {c.height} px</p>
	<ColorField label="Background" value={c.background} optional onchange={(v) => ed.canvas({ background: v })} />

	<div class="buttons">
		<Button variant="tonal" onclick={() => captionBar('top')}>Caption bar on top</Button>
		<Button variant="tonal" onclick={() => captionBar('bottom')}>Caption bar below</Button>
	</div>

	<h3 class="title-small">Crop (pixels off each side)</h3>
	<div class="trim">
		<TextFieldOutlined label="Top" type="number" min="0" bind:value={trim.top} />
		<TextFieldOutlined label="Right" type="number" min="0" bind:value={trim.right} />
		<TextFieldOutlined label="Bottom" type="number" min="0" bind:value={trim.bottom} />
		<TextFieldOutlined label="Left" type="number" min="0" bind:value={trim.left} />
	</div>
	<div>
		<Button variant="tonal" iconType="left" onclick={crop}><Icon icon={icons.crop} />Crop</Button>
	</div>

	<h3 class="title-small">Rotate</h3>
	<div class="buttons">
		<Button variant="outlined" iconType="left" onclick={() => turn(-90)}><Icon icon={icons.rotateLeft} />Left</Button>
		<Button variant="outlined" iconType="left" onclick={() => turn(90)}><Icon icon={icons.rotateRight} />Right</Button>
	</div>
</div>

<style>
	.panel {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}
	h3 {
		margin: 8px 0 0;
	}
	.buttons {
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
	}
	.trim {
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 8px;
	}
	.trim > :global(.m3-container) {
		min-width: 0;
	}
</style>
