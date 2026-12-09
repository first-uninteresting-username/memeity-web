<script lang="ts">
	// One template: fill its slots and start a meme (POST /documents {template_id, fill}), or
	// edit, rename or delete the template itself.
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { api, errorText } from '#lib/api/client.js';
	import type { components } from '#lib/api/schema.js';
	import TopBar from '#lib/components/TopBar.svelte';
	import ImagePicker from '#lib/components/editor/ImagePicker.svelte';
	import { icons } from '#lib/icons.js';
	import { lib } from '#lib/library.svelte.js';
	import { Button, Dialog, Icon, TextFieldOutlined, TextFieldOutlinedMultiline } from 'm3-svelte';

	type Template = components['schemas']['Template'];
	type Source = { meme: string } | { asset: string };

	let tpl = $state<Template | null>(null);
	let texts = $state<Record<string, string>>({});
	let images = $state<Record<string, Source>>({});
	let busy = $state(false);

	// The image slot the picker is choosing for.
	let pickingFor = $state<string | null>(null);
	let pickerOpen = $state(false);

	let renameOpen = $state(false);
	let newName = $state('');
	let deleteOpen = $state(false);

	$effect(() => {
		load(page.params.id!);
	});

	async function load(id: string) {
		const { data, error } = await api.GET('/api/v1/templates/{id}', { params: { path: { id } } });
		if (error || !data) {
			lib.toast(errorText(error));
			return goto('/templates');
		}
		tpl = data;
		texts = Object.fromEntries(data.slots.filter((s) => s.type === 'text').map((s) => [s.name, s.text ?? '']));
		images = {};
	}

	const preview = (src: Source) =>
		'meme' in src ? `/api/v1/memes/${src.meme}/thumb?w=160` : `/api/v1/assets/${src.asset}/file`;

	function pick(slot: string) {
		pickingFor = slot;
		pickerOpen = true;
	}

	/** Creates a document from the template; `fill` is left out to edit the template itself. */
	async function start(fill: boolean) {
		if (!tpl) return;
		busy = true;
		const { data, error } = await api.POST('/api/v1/documents', {
			body: { template_id: tpl.id, fill: fill ? { ...texts, ...images } : {} }
		});
		busy = false;
		if (error || !data) return lib.toast(errorText(error));
		goto(`/edit/${data.id}`);
	}

	async function rename(e: SubmitEvent) {
		e.preventDefault();
		if (!tpl || !newName.trim()) return;
		const { data, error } = await api.PATCH('/api/v1/templates/{id}', {
			params: { path: { id: tpl.id } },
			body: { name: newName.trim() }
		});
		if (error || !data) return lib.toast(errorText(error));
		tpl = data;
		renameOpen = false;
	}

	async function remove() {
		if (!tpl) return;
		deleteOpen = false;
		const { error } = await api.DELETE('/api/v1/templates/{id}', { params: { path: { id: tpl.id } } });
		if (error) return lib.toast(errorText(error));
		lib.toast(`Deleted “${tpl.name}”`);
		goto('/templates');
	}
</script>

<TopBar>
	<Button variant="text" iconType="full" aria-label="Back to templates" title="Back" href="/templates">
		<Icon icon={icons.back} />
	</Button>
	<h1 class="title-large title">{tpl?.name ?? ''}</h1>
	{#if tpl}
		<Button variant="text" iconType="full" aria-label="Edit the template" title="Edit the template" disabled={busy} onclick={() => start(false)}>
			<Icon icon={icons.layers} />
		</Button>
		<Button variant="text" iconType="full" aria-label="Rename" title="Rename" onclick={() => ((newName = tpl!.name), (renameOpen = true))}>
			<Icon icon={icons.edit} />
		</Button>
		<Button variant="text" iconType="full" aria-label="Delete the template" title="Delete" onclick={() => (deleteOpen = true)}>
			<Icon icon={icons.delete} />
		</Button>
	{/if}
</TopBar>

{#if tpl}
	<main>
		<img class="preview" src="{tpl.thumb_url}?w=640" alt="Preview of {tpl.name}" style:aspect-ratio="{tpl.width} / {tpl.height}" />
		<form
			class="fill"
			onsubmit={(e) => {
				e.preventDefault();
				start(true);
			}}
		>
			{#each tpl.slots as s (s.name)}
				{#if s.type === 'text'}
					<TextFieldOutlinedMultiline label={s.name} bind:value={texts[s.name]} />
				{:else}
					{@const src = images[s.name]}
					<div class="image-slot">
						{#if src}
							<img src={preview(src)} alt="" />
						{:else}
							<span class="empty"><Icon icon={icons.image} /></span>
						{/if}
						<div class="slot-text">
							<span class="body-large">{s.name}</span>
							<span class="body-small muted">{src ? 'Picture chosen' : 'Empty: you can also fill it in the editor'}</span>
						</div>
						<Button type="button" variant="tonal" onclick={() => pick(s.name)}>{src ? 'Change' : 'Choose'}</Button>
					</div>
				{/if}
			{:else}
				<p class="body-medium muted">This template has no slots to fill.</p>
			{/each}
			<div class="actions">
				<Button variant="filled" iconType="left" disabled={busy}><Icon icon={icons.newImage} />Make a meme</Button>
			</div>
		</form>
	</main>

	<ImagePicker
		bind:open={pickerOpen}
		onpick={(source) => {
			if (pickingFor) images[pickingFor] = source;
		}}
	/>

	<Dialog headline="Rename template" icon={icons.template} bind:open={renameOpen}>
		<form id="rename-template" onsubmit={rename}>
			<TextFieldOutlined label="Name" bind:value={newName} required />
		</form>
		{#snippet buttons()}
			<Button variant="text" onclick={() => (renameOpen = false)}>Cancel</Button>
			<Button form="rename-template" disabled={!newName.trim()}>Rename</Button>
		{/snippet}
	</Dialog>

	<Dialog headline="Delete “{tpl.name}”?" icon={icons.delete} bind:open={deleteOpen}>
		Memes and documents made from it stay.
		{#snippet buttons()}
			<Button variant="text" onclick={() => (deleteOpen = false)}>Cancel</Button>
			<Button variant="text" onclick={remove}>Delete</Button>
		{/snippet}
	</Dialog>
{/if}

<style>
	.title {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	main {
		display: grid;
		grid-template-columns: 1fr;
		gap: 24px;
		padding: 0 16px 32px;
		max-width: 1100px;
	}
	@media (min-width: 840px) {
		main {
			grid-template-columns: minmax(0, 1fr) minmax(280px, 400px);
			align-items: start;
		}
	}
	.preview {
		display: block;
		width: 100%;
		max-height: 70vh;
		object-fit: contain;
		border-radius: var(--m3-shape-medium);
		background: var(--m3c-surface-container);
	}
	.fill {
		display: flex;
		flex-direction: column;
		gap: 12px;
	}
	.fill > :global(.m3-container) {
		width: 100%;
	}
	.image-slot {
		display: flex;
		align-items: center;
		gap: 12px;
	}
	.image-slot img,
	.empty {
		width: 56px;
		height: 56px;
		flex-shrink: 0;
		object-fit: cover;
		border-radius: var(--m3-shape-small);
		background: var(--m3c-surface-container);
	}
	.empty {
		display: grid;
		place-items: center;
		color: var(--m3c-on-surface-variant);
	}
	.slot-text {
		display: flex;
		flex-direction: column;
		flex: 1;
		min-width: 0;
	}
	.actions {
		display: flex;
		justify-content: flex-end;
	}
</style>
