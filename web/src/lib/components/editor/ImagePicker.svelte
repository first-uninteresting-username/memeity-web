<script lang="ts">
	// Pick an image layer's source: a meme from the library (searchable) or a new sticker
	// uploaded as an asset.
	import { api, errorText } from '#lib/api/client.js';
	import type { components } from '#lib/api/schema.js';
	import { lib } from '#lib/library.svelte.js';
	import { Button, Dialog, TextFieldOutlined } from 'm3-svelte';

	type Meme = components['schemas']['Meme'];

	let { open = $bindable(), onpick }: { open: boolean; onpick: (source: { meme: string } | { asset: string }) => void } =
		$props();

	let q = $state('');
	let items = $state<Meme[]>([]);
	let file: HTMLInputElement;

	let timer: ReturnType<typeof setTimeout>;
	$effect(() => {
		if (!open) return;
		const query = q;
		clearTimeout(timer);
		timer = setTimeout(async () => {
			const { data } = await api.GET('/api/v1/memes', { params: { query: { q: query || undefined, limit: 30 } } });
			items = data?.items ?? [];
		}, 200);
	});

	function pick(source: { meme: string } | { asset: string }) {
		open = false;
		onpick(source);
	}

	async function uploadSticker(e: Event) {
		const input = e.target as HTMLInputElement;
		const f = input.files?.[0];
		input.value = '';
		if (!f) return;
		const form = new FormData();
		form.append('file', f, f.name);
		const { data, error } = await api.POST('/api/v1/assets', { body: {} as never, bodySerializer: () => form });
		if (error || !data?.length) return lib.toast(errorText(error));
		pick({ asset: data[0].id });
	}
</script>

<Dialog headline="Add an image" bind:open>
	<div class="picker">
		<TextFieldOutlined label="Search memes" bind:value={q} />
		<div class="grid">
			{#each items as m (m.id)}
				<button class="m3-layer" onclick={() => pick({ meme: m.id })} title={m.title}>
					<img src="{m.thumb_url}?w=160" alt={m.title} loading="lazy" />
				</button>
			{:else}
				<p class="body-medium muted">No memes found.</p>
			{/each}
		</div>
	</div>
	{#snippet buttons()}
		<Button variant="text" onclick={() => file.click()}>Upload a sticker</Button>
		<Button variant="text" onclick={() => (open = false)}>Cancel</Button>
	{/snippet}
</Dialog>
<input bind:this={file} class="visually-hidden" type="file" accept="image/png,image/jpeg,image/webp" onchange={uploadSticker} />

<style>
	.picker {
		display: flex;
		flex-direction: column;
		gap: 12px;
		width: min(560px, 80vw);
		--m3v-background: var(--m3c-surface-container-high);
	}
	.picker > :global(.m3-container) {
		width: 100%;
	}
	.grid {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(96px, 1fr));
		gap: 8px;
		max-height: 50vh;
		overflow-y: auto;
	}
	button {
		aspect-ratio: 1;
		padding: 0;
		border: 0;
		border-radius: var(--m3-shape-small);
		overflow: hidden;
		background: var(--m3c-surface-container);
		cursor: pointer;
	}
	img {
		width: 100%;
		height: 100%;
		object-fit: cover;
		display: block;
	}
</style>
