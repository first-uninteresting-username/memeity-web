<script lang="ts">
	import { api, errorText } from '#lib/api/client.js';
	import type { components } from '#lib/api/schema.js';
	import { goto } from '$app/navigation';
	import { editMeme } from '#lib/editor.svelte.js';
	import { icons } from '#lib/icons.js';
	import { lib, type Meme } from '#lib/library.svelte.js';
	import {
		Button,
		Chip,
		Dialog,
		Icon,
		SelectOutlined,
		TextFieldOutlined,
		TextFieldOutlinedMultiline
	} from 'm3-svelte';
	import { onMount } from 'svelte';
	import ShareDialog from './ShareDialog.svelte';

	type Patch = components['schemas']['MemePatch'];

	let {
		meme,
		onclose,
		onchange,
		ondelete
	}: { meme: Meme; onclose: () => void; onchange: (m: Meme) => void; ondelete: () => void } = $props();

	let dialog: HTMLDialogElement;
	// Local copies for editing; saved on change/blur.
	let title = $state('');
	let ocr = $state('');
	let notes = $state('');
	let source = $state('');
	let newTag = $state('');

	$effect(() => {
		title = meme.title;
		ocr = meme.ocr_text;
		notes = meme.notes;
		source = meme.source_url ?? '';
	});

	onMount(() => dialog.showModal());

	// While OCR is queued or running, check back until the text arrives.
	$effect(() => {
		if (meme.ocr_state !== 'pending') return;
		const id = meme.id;
		const t = setInterval(async () => {
			const { data } = await api.GET('/api/v1/memes/{id}', { params: { path: { id } } });
			if (data && data.ocr_state !== 'pending') onchange(data);
		}, 2000);
		return () => clearInterval(t);
	});

	let sharing = $state(false);

	// Re-reading hand-corrected text replaces it, so ask first.
	let confirmOcr = $state(false);

	async function readAgain() {
		const force = meme.ocr_state === 'manual';
		if (force && !confirmOcr) {
			confirmOcr = true;
			return;
		}
		confirmOcr = false;
		const { error } = await api.POST('/api/v1/memes/{id}/ocr', {
			params: { path: { id: meme.id }, query: { force } }
		});
		if (error) return lib.toast(errorText(error));
		onchange({ ...meme, ocr_state: 'pending' });
		lib.watchJobs();
	}

	const ocrNote: Record<string, string> = $derived({
		pending: 'Reading the text in the image…',
		done: meme.ocr_text ? 'Found automatically. Fix mistakes here.' : 'No text found. Type it in if there is some.',
		failed: 'Couldn’t read the text in this image.',
		manual: 'Corrected by you; never overwritten.'
	});

	async function save(patch: Patch) {
		const { data, error } = await api.PATCH('/api/v1/memes/{id}', {
			params: { path: { id: meme.id } },
			body: patch
		});
		if (error || !data) return lib.toast(errorText(error));
		onchange(data);
	}

	function saveText(field: 'title' | 'ocr_text' | 'notes', value: string, current: string) {
		if (value.trim() !== current.trim()) save({ [field]: value });
	}

	async function toggleTag(id: string) {
		const ids = meme.tags.map((t) => t.id);
		await save({ tags: ids.includes(id) ? ids.filter((t) => t !== id) : [...ids, id] });
	}

	async function addTag(e: SubmitEvent) {
		e.preventDefault();
		const name = newTag.trim().replace(/^#/, '').replace(/\s+/g, '-');
		if (!name) return;
		let tag = lib.tags.find((t) => t.name.toLowerCase() === name.toLowerCase());
		if (!tag) {
			const { data, error } = await api.POST('/api/v1/tags', { body: { name } });
			if (error || !data) return lib.toast(errorText(error));
			tag = data;
		}
		newTag = '';
		const id = tag.id;
		if (!meme.tags.some((t) => t.id === id)) await save({ tags: [...meme.tags.map((t) => t.id), id] });
	}

	async function trash() {
		const { error } = await api.DELETE('/api/v1/memes/{id}', { params: { path: { id: meme.id } } });
		if (error) return lib.toast(errorText(error));
		lib.toast('Moved to the trash');
		dialog.close();
		ondelete();
	}

	async function edit() {
		const id = await editMeme(meme);
		if (!id) return;
		dialog.close();
		goto(`/edit/${id}`);
	}

	const folderOptions = $derived([
		{ text: 'Library (top level)', value: '' },
		...lib.folders.map((f) => ({ text: f.path, value: f.id }))
	]);

	const kb = (n: number) => (n > 1048576 ? `${(n / 1048576).toFixed(1)} MB` : `${Math.round(n / 1024)} KB`);
	const date = (s: number) => new Date(s * 1000).toLocaleDateString();
</script>

<dialog bind:this={dialog} onclose={onclose} aria-labelledby="meme-title">
	<div class="layout">
		<figure>
			<img src={meme.file_url} alt={meme.title} width={meme.width} height={meme.height} />
		</figure>
		<div class="side">
			<div class="row">
				<h2 id="meme-title" class="visually-hidden">{meme.title}</h2>
				<Button variant="filled" iconType="left" onclick={() => lib.copy(meme)}><Icon icon={icons.copy} />Copy</Button>
				<Button variant="tonal" iconType="left" onclick={edit}><Icon icon={icons.edit} />Edit</Button>
				<Button variant="text" iconType="full" href={meme.file_url} download={meme.file_name} aria-label="Download" title="Download"
					><Icon icon={icons.download} /></Button
				>
				<Button variant="text" iconType="full" aria-label="Share a link" title="Share a link" onclick={() => (sharing = true)}
					><Icon icon={icons.share} /></Button
				>
				<span class="spacer"></span>
				<Button
					variant={meme.favorite ? 'tonal' : 'text'}
					iconType="full"
					aria-label={meme.favorite ? 'Remove from favorites' : 'Add to favorites'}
					aria-pressed={meme.favorite}
					onclick={() => save({ favorite: !meme.favorite })}><Icon icon={meme.favorite ? icons.star : icons.starOutline} /></Button
				>
				<Button variant="text" iconType="full" aria-label="Close" onclick={() => dialog.close()}><Icon icon={icons.close} /></Button>
			</div>

			<div class="field">
				<TextFieldOutlined
					label="Title"
					bind:value={title}
					onblur={() => saveText('title', title, meme.title)}
					onkeydown={(e) => e.key === 'Enter' && (e.target as HTMLInputElement).blur()}
				/>
				<span class="supporting">File: {meme.folder_path ? `${meme.folder_path}/` : ''}{meme.file_name}</span>
			</div>

			<SelectOutlined
				label="Folder"
				width="100%"
				options={folderOptions}
				value={meme.folder_id ?? ''}
				onchange={(e) => save({ folder_id: (e.target as HTMLSelectElement).value || null })}
			/>

			<div class="field">
				<span class="supporting">Tags</span>
				<div class="chips">
					{#each lib.tags as t (t.id)}
						{@const on = meme.tags.some((x) => x.id === t.id)}
						<Chip variant="general" selected={on} aria-pressed={on} icon={on ? icons.check : undefined} onclick={() => toggleTag(t.id)}>
							<span class="dot" style:background={t.color}></span>{t.name}
						</Chip>
					{/each}
				</div>
				<form class="add-tag" onsubmit={addTag}>
					<div class="grow">
						<TextFieldOutlined label="New tag" bind:value={newTag} />
					</div>
					<Button variant="tonal" iconType="full" aria-label="Add tag" disabled={!newTag.trim()}><Icon icon={icons.add} /></Button>
				</form>
			</div>

			<div class="field">
				<TextFieldOutlinedMultiline
					label="Text in the image"
					bind:value={ocr}
					onblur={() => saveText('ocr_text', ocr, meme.ocr_text)}
				/>
				<div class="ocr-row">
					<span class="supporting" class:error={meme.ocr_state === 'failed'}>{ocrNote[meme.ocr_state] ?? ''}</span>
					{#if meme.ocr_state !== 'pending'}
						<Button variant="text" size="xs" iconType="left" onclick={readAgain}>
							<Icon icon={icons.refresh} />{meme.ocr_state === 'failed' ? 'Try again' : 'Read again'}
						</Button>
					{/if}
				</div>
			</div>

			<TextFieldOutlinedMultiline label="Notes" bind:value={notes} onblur={() => saveText('notes', notes, meme.notes)} />

			<TextFieldOutlined
				label="Source URL"
				type="url"
				bind:value={source}
				onblur={() => source.trim() !== (meme.source_url ?? '') && save({ source_url: source.trim() || null })}
			/>

			<p class="meta body-medium">
				{meme.width}×{meme.height} · {kb(meme.size)} · added {date(meme.created_at)} · copied {meme.times_copied}×
			</p>
			<div class="danger">
				<Button variant="text" iconType="left" onclick={trash}><Icon icon={icons.delete} />Move to trash</Button>
			</div>
		</div>
	</div>

	<ShareDialog memeId={meme.id} title={meme.title} bind:open={sharing} />

	<Dialog headline="Replace your corrected text?" icon={icons.refresh} bind:open={confirmOcr}>
		OCR will read the image again and overwrite the text you corrected.
		{#snippet buttons()}
			<Button variant="text" onclick={() => (confirmOcr = false)}>Cancel</Button>
			<Button variant="text" onclick={readAgain}>Replace</Button>
		{/snippet}
	</Dialog>
</dialog>

<style>
	dialog {
		width: min(1100px, calc(100vw - 32px));
		max-height: calc(100dvh - 32px);
		padding: 0;
		border: 0;
		border-radius: var(--m3-shape-extra-large);
		background: var(--m3c-surface-container-low);
		--m3v-background: var(--m3c-surface-container-low);
		color: var(--m3c-on-surface);
	}
	dialog::backdrop {
		background: --translucent(var(--m3c-scrim), 0.32);
	}
	@media (max-width: 599px) {
		dialog {
			width: 100vw;
			max-width: 100vw;
			height: 100dvh;
			max-height: 100dvh;
			border-radius: 0;
		}
	}
	.layout {
		display: grid;
		grid-template-columns: 1fr;
	}
	@media (min-width: 840px) {
		.layout {
			grid-template-columns: minmax(0, 1.4fr) minmax(320px, 1fr);
		}
		figure {
			position: sticky;
			top: 0;
			max-height: calc(100dvh - 32px);
		}
	}
	figure {
		margin: 0;
		display: grid;
		place-items: center;
		background: var(--m3c-surface-container-highest);
		min-height: 200px;
	}
	figure img {
		max-width: 100%;
		max-height: calc(100dvh - 32px);
		width: auto;
		height: auto;
		object-fit: contain;
	}
	.side {
		display: flex;
		flex-direction: column;
		gap: 20px;
		padding: 16px 24px 24px;
	}
	.row {
		display: flex;
		align-items: center;
		gap: 8px;
		flex-wrap: wrap;
	}
	.spacer {
		flex: 1;
	}
	.field {
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.supporting {
		padding-left: 16px;
		color: var(--m3c-on-surface-variant);
		@apply --m3-body-small;
	}
	.supporting.error {
		color: var(--m3c-error);
	}
	.chips {
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
	}
	.dot {
		display: inline-block;
		width: 10px;
		height: 10px;
		margin-right: 6px;
		border-radius: 50%;
	}
	.add-tag {
		display: flex;
		align-items: center;
		gap: 8px;
		margin-top: 4px;
	}
	.grow {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
	}
	.ocr-row {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
		min-height: 40px;
	}
	.meta {
		color: var(--m3c-on-surface-variant);
		margin: 0;
	}
	.danger {
		align-self: flex-start;
		--m3c-primary: var(--m3c-error);
	}
</style>
