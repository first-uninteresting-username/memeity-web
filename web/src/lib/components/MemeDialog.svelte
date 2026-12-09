<script lang="ts">
	import { api, errorText } from '#lib/api/client.js';
	import type { components } from '#lib/api/schema.js';
	import Icon from '#lib/components/Icon.svelte';
	import { lib, type Meme } from '#lib/library.svelte.js';
	import { onMount } from 'svelte';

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

	async function readAgain() {
		const force = meme.ocr_state === 'manual';
		if (force && !confirm('Replace your corrected text with freshly recognized text?')) return;
		const { error } = await api.POST('/api/v1/memes/{id}/ocr', {
			params: { path: { id: meme.id }, query: { force } }
		});
		if (error) return lib.toast(errorText(error));
		onchange({ ...meme, ocr_state: 'pending' });
		lib.watchJobs();
	}

	const ocrNote: Record<string, string> = {
		pending: 'Reading the text in the image…',
		done: 'Found automatically. Fix mistakes here.',
		failed: 'Couldn’t read the text in this image.',
		manual: 'Corrected by you; never overwritten.'
	};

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
				<button class="btn btn-filled" onclick={() => lib.copy(meme)}><Icon name="copy" size={18} />Copy</button>
				<a class="btn btn-text" href={meme.file_url} download={meme.file_name}>Download</a>
				<span class="spacer"></span>
				<button
					class="icon-btn"
					class:selected={meme.favorite}
					aria-label={meme.favorite ? 'Remove from favorites' : 'Add to favorites'}
					aria-pressed={meme.favorite}
					onclick={() => save({ favorite: !meme.favorite })}><Icon name={meme.favorite ? 'star' : 'starOutline'} /></button
				>
				<button class="icon-btn" aria-label="Close" onclick={() => dialog.close()}><Icon name="close" /></button>
			</div>

			<div class="field">
				<label for="m-title">Title</label>
				<input
					id="m-title"
					bind:value={title}
					onblur={() => saveText('title', title, meme.title)}
					onkeydown={(e) => e.key === 'Enter' && (e.target as HTMLInputElement).blur()}
				/>
				<span class="supporting">File: {meme.folder_path ? `${meme.folder_path}/` : ''}{meme.file_name}</span>
			</div>

			<div class="field">
				<label for="m-folder">Folder</label>
				<select
					id="m-folder"
					class="select tall"
					value={meme.folder_id ?? ''}
					onchange={(e) => save({ folder_id: (e.target as HTMLSelectElement).value || null })}
				>
					<option value="">Library (top level)</option>
					{#each lib.folders as f (f.id)}<option value={f.id}>{f.path}</option>{/each}
				</select>
			</div>

			<div class="field">
				<span class="label">Tags</span>
				<div class="chips">
					{#each lib.tags as t (t.id)}
						{@const on = meme.tags.some((x) => x.id === t.id)}
						<button class="chip" class:selected={on} aria-pressed={on} onclick={() => toggleTag(t.id)}>
							<span class="dot" style:background={t.color}></span>{t.name}
						</button>
					{/each}
				</div>
				<form class="add-tag" onsubmit={addTag}>
					<input aria-label="New tag" placeholder="New tag" bind:value={newTag} />
					<button class="icon-btn" aria-label="Add tag" disabled={!newTag.trim()}><Icon name="add" /></button>
				</form>
			</div>

			<div class="field">
				<label for="m-ocr">Text in the image</label>
				<textarea
					id="m-ocr"
					bind:value={ocr}
					placeholder={meme.ocr_state === 'pending' ? 'Reading…' : meme.ocr_state === 'done' ? 'No text found' : ''}
					onblur={() => saveText('ocr_text', ocr, meme.ocr_text)}
				></textarea>
				<div class="ocr-row">
					<span class="supporting" class:error={meme.ocr_state === 'failed'}>{ocrNote[meme.ocr_state] ?? ''}</span>
					{#if meme.ocr_state !== 'pending'}
						<button class="btn btn-text small" onclick={readAgain}>
							<Icon name="refresh" size={18} />{meme.ocr_state === 'failed' ? 'Try again' : 'Read again'}
						</button>
					{/if}
				</div>
			</div>

			<div class="field">
				<label for="m-notes">Notes</label>
				<textarea id="m-notes" bind:value={notes} onblur={() => saveText('notes', notes, meme.notes)}></textarea>
			</div>

			<div class="field">
				<label for="m-source">Source URL</label>
				<input
					id="m-source"
					type="url"
					bind:value={source}
					onblur={() => source.trim() !== (meme.source_url ?? '') && save({ source_url: source.trim() || null })}
				/>
			</div>

			<p class="meta body-medium">
				{meme.width}×{meme.height} · {kb(meme.size)} · added {date(meme.created_at)} · copied {meme.times_copied}×
			</p>
			<button class="btn btn-text danger" onclick={trash}><Icon name="delete" size={18} />Move to trash</button>
		</div>
	</div>
</dialog>

<style>
	dialog {
		width: min(1100px, calc(100vw - 32px));
		max-height: calc(100dvh - 32px);
		padding: 0;
		border: 0;
		border-radius: var(--md-sys-shape-corner-extra-large);
		background: var(--md-sys-color-surface-container-low);
		color: var(--md-sys-color-on-surface);
	}
	dialog::backdrop {
		background: rgb(0 0 0 / 0.4);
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
		background: var(--md-sys-color-surface-container-highest);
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
	.label {
		font-size: 12px;
		color: var(--md-sys-color-on-surface-variant);
		padding-left: 16px;
	}
	.tall {
		height: 56px;
	}
	.add-tag {
		display: flex;
		align-items: center;
		gap: 4px;
		margin-top: 4px;
	}
	.add-tag input {
		flex: 1;
		height: 40px;
		padding: 0 12px;
		border: 1px solid var(--md-sys-color-outline-variant);
		border-radius: var(--md-sys-shape-corner-small);
		background: transparent;
		color: inherit;
		font: inherit;
		font-size: 14px;
	}
	.ocr-row {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
		min-height: 40px;
	}
	.ocr-row .error {
		color: var(--md-sys-color-error);
	}
	.small {
		height: 32px;
		flex-shrink: 0;
	}
	.meta {
		color: var(--md-sys-color-on-surface-variant);
		margin: 0;
	}
	.danger {
		align-self: flex-start;
		color: var(--md-sys-color-error);
	}
</style>
