<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { api, errorText } from '#lib/api/client.js';
	import Icon from '#lib/components/Icon.svelte';
	import MemeDialog from '#lib/components/MemeDialog.svelte';
	import { lib, type Meme, type Sort } from '#lib/library.svelte.js';
	import { onMount, untrack } from 'svelte';

	// Filters live in the URL, so back/forward and reloads keep them.
	const params = $derived(page.url.searchParams);
	const q = $derived(params.get('q') ?? '');
	const folder = $derived(params.get('folder'));
	const tag = $derived(params.get('tag'));
	const fav = $derived(params.get('fav') === '1');
	const sort = $derived((params.get('sort') as Sort | null) ?? undefined);

	let items = $state<Meme[]>([]);
	let total = $state(0);
	let cursor = $state<string | null>(null);
	let loading = $state(false);
	let failed = $state('');
	let open = $state<Meme | null>(null);
	let selecting = $state(false);
	let selected = $state<Set<string>>(new Set());
	let dragging = $state(false);
	let search = $state('');
	let fileInput: HTMLInputElement;
	let sentinel: HTMLElement;

	const heading = $derived(
		fav
			? 'Favorites'
			: tag
				? `#${lib.tags.find((t) => t.id === tag)?.name ?? 'tag'}`
				: folder
					? lib.folderName(folder)
					: q
						? 'Search'
						: 'All memes'
	);

	function query(extra: Record<string, string | null>) {
		const u = new URL(page.url.href);
		for (const [k, v] of Object.entries(extra)) {
			if (v === null || v === '') u.searchParams.delete(k);
			else u.searchParams.set(k, v);
		}
		return `${u.pathname}${u.search}`;
	}

	async function load(reset: boolean) {
		if (loading && !reset) return;
		loading = true;
		failed = '';
		const { data, error } = await api.GET('/api/v1/memes', {
			params: {
				query: {
					q: q || undefined,
					folder: folder ?? undefined,
					tag: tag ? [tag] : undefined,
					favorite: fav ? true : undefined,
					sort,
					cursor: reset ? undefined : (cursor ?? undefined),
					limit: 60
				}
			}
		});
		loading = false;
		if (error || !data) {
			failed = errorText(error);
			return;
		}
		items = reset ? data.items : [...items, ...data.items];
		total = data.total;
		cursor = data.next_cursor ?? null;
	}

	// Reload whenever the filters change or something was edited elsewhere.
	$effect(() => {
		void [q, folder, tag, fav, sort, lib.version];
		search = q;
		selected = new Set();
		untrack(() => load(true));
	});

	// Debounced search typing → URL.
	let typing: ReturnType<typeof setTimeout>;
	function onSearch() {
		clearTimeout(typing);
		typing = setTimeout(() => goto(query({ q: search.trim() }), { replace: true, reset: false }), 250);
	}

	onMount(() => {
		const io = new IntersectionObserver((entries) => {
			if (entries[0].isIntersecting && cursor) load(false);
		}, { rootMargin: '600px' });
		io.observe(sentinel);

		// Paste an image anywhere (outside text fields) to upload it.
		const onPaste = (e: ClipboardEvent) => {
			const target = e.target;
			if (target instanceof Element && target.closest('input, textarea, [contenteditable]')) return;
			const files = [...(e.clipboardData?.files ?? [])].filter((f) => f.type.startsWith('image/'));
			if (!files.length) return;
			e.preventDefault();
			const d = new Date();
			const pad = (n: number) => String(n).padStart(2, '0');
			const stamp = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}-${pad(d.getMinutes())}`;
			const named = files.map((f, i) => new File([f], f.name && f.name !== 'image.png' ? f.name : `pasted ${stamp}${i ? ` ${i + 1}` : ''}.png`, { type: f.type }));
			lib.upload(named, uploadFolder());
		};
		window.addEventListener('paste', onPaste);
		return () => {
			io.disconnect();
			window.removeEventListener('paste', onPaste);
		};
	});

	const uploadFolder = () => (folder && folder !== 'root' ? folder : null);

	function onDrop(e: DragEvent) {
		e.preventDefault();
		dragging = false;
		const files = [...(e.dataTransfer?.files ?? [])];
		if (files.length) lib.upload(files, uploadFolder());
	}

	function onDragOver(e: DragEvent) {
		if (!e.dataTransfer?.types.includes('Files')) return;
		e.preventDefault();
		dragging = true;
	}

	function clickCard(m: Meme) {
		if (selecting) {
			const next = new Set(selected);
			if (next.has(m.id)) next.delete(m.id);
			else next.add(m.id);
			selected = next;
		} else {
			open = m;
		}
	}

	function updated(m: Meme) {
		const i = items.findIndex((x) => x.id === m.id);
		if (i >= 0) items[i] = m;
		open = m;
		lib.refresh();
	}

	async function bulk(body: { action: 'move'; folder_id: string | null } | { action: 'tag' | 'untag'; tag_ids: string[] } | { action: 'trash' | 'ocr' } | { action: 'favorite'; value: boolean }) {
		const ids = [...selected];
		const { data, error } = await api.POST('/api/v1/memes/bulk', { body: { ids, ...body } as never });
		if (error || !data) return lib.toast(errorText(error));
		const n = (k: number) => `${k} ${k === 1 ? 'meme' : 'memes'}`;
		lib.toast(
			body.action === 'ocr'
				? `Reading the text in ${n(data.updated)} again` + (data.updated < ids.length ? ` (${ids.length - data.updated} corrected by hand, skipped)` : '')
				: `${n(ids.length)} updated`
		);
		selecting = false;
		lib.changed();
	}

	function onBulkMove(e: Event) {
		const v = (e.target as HTMLSelectElement).value;
		(e.target as HTMLSelectElement).value = '';
		if (v) bulk({ action: 'move', folder_id: v === 'root' ? null : v });
	}

	function onBulkTag(e: Event) {
		const v = (e.target as HTMLSelectElement).value;
		(e.target as HTMLSelectElement).value = '';
		if (v) bulk({ action: 'tag', tag_ids: [v] });
	}
</script>

<svelte:window ondragover={onDragOver} ondragleave={(e) => !e.relatedTarget && (dragging = false)} ondrop={onDrop} />

<header class="top-bar">
	<button class="icon-btn menu-btn" aria-label="Menu" onclick={() => (lib.drawerOpen = true)}><Icon name="menu" /></button>
	<label class="search">
		<Icon name="search" />
		<span class="visually-hidden">Search memes</span>
		<input type="search" placeholder="Search text, titles, #tags" bind:value={search} oninput={onSearch} />
	</label>
	<button
		class="icon-btn"
		class:selected={selecting}
		aria-label="Select memes"
		aria-pressed={selecting}
		title="Select"
		onclick={() => {
			selecting = !selecting;
			selected = new Set();
		}}><Icon name="select" /></button
	>
</header>

<main>
	<div class="heading">
		<div>
			<h1 class="title-large">{heading}</h1>
			<p class="body-medium muted">
				{total} {total === 1 ? 'meme' : 'memes'}{#if lib.ocrPending}{` · reading text in ${lib.ocrPending} ${lib.ocrPending === 1 ? 'image' : 'images'}…`}{/if}
			</p>
		</div>
		<label>
			<span class="visually-hidden">Sort</span>
			<select class="select" value={sort ?? ''} onchange={(e) => goto(query({ sort: (e.target as HTMLSelectElement).value }), { reset: false })}>
				<option value="">{q ? 'Best match' : 'Default order'}</option>
				<option value="newest">Newest</option>
				<option value="oldest">Oldest</option>
				<option value="most_copied">Most copied</option>
				<option value="title">Title</option>
			</select>
		</label>
	</div>

	{#if failed}
		<p class="error-banner" role="alert">{failed}</p>
	{:else if !loading && items.length === 0}
		<section class="empty">
			<p class="title-medium">{q || tag || fav ? 'Nothing matches' : 'No memes here yet'}</p>
			<p class="body-medium muted">
				{q || tag || fav ? 'Try another search.' : 'Upload, drop or paste images to add them.'}
			</p>
		</section>
	{/if}

	<div class="grid">
		{#each items as m (m.id)}
			<div class="card" class:picked={selected.has(m.id)}>
				<button class="open" onclick={() => clickCard(m)} aria-label={m.title}>
					<img
						src="{m.thumb_url}?w=320"
						alt={m.title}
						loading="lazy"
						width={Math.min(m.width, 320)}
						height={Math.round((Math.min(m.width, 320) * m.height) / m.width)}
					/>
				</button>
				{#if selecting}
					<span class="check" aria-hidden="true">{#if selected.has(m.id)}<Icon name="check" size={18} />{/if}</span>
				{:else}
					<button class="copy" aria-label="Copy {m.title}" title="Copy" onclick={() => lib.copy(m)}>
						<Icon name="copy" size={20} />
					</button>
				{/if}
				<div class="caption">{m.title}</div>
			</div>
		{/each}
	</div>
	<div bind:this={sentinel} class="sentinel">{#if loading}<span class="muted body-medium">Loading…</span>{/if}</div>
</main>

{#if selecting && selected.size}
	<div class="bulk-bar" role="toolbar" aria-label="Selected memes">
		<span class="label-large">{selected.size} selected</span>
		<select class="select" aria-label="Move to folder" onchange={onBulkMove}>
			<option value="">Move to…</option>
			<option value="root">Library (top level)</option>
			{#each lib.folders as f (f.id)}<option value={f.id}>{f.path}</option>{/each}
		</select>
		{#if lib.tags.length}
			<select class="select" aria-label="Add tag" onchange={onBulkTag}>
				<option value="">Add tag…</option>
				{#each lib.tags as t (t.id)}<option value={t.id}>{t.name}</option>{/each}
			</select>
		{/if}
		<button class="icon-btn" aria-label="Favorite" title="Favorite" onclick={() => bulk({ action: 'favorite', value: true })}><Icon name="star" /></button>
		<button class="icon-btn" aria-label="Read text again" title="Read text again" onclick={() => bulk({ action: 'ocr' })}><Icon name="refresh" /></button>
		<button class="icon-btn" aria-label="Move to trash" title="Move to trash" onclick={() => bulk({ action: 'trash' })}><Icon name="delete" /></button>
	</div>
{:else}
	<button class="fab" onclick={() => fileInput.click()}><Icon name="upload" />Upload</button>
{/if}
<input
	bind:this={fileInput}
	class="visually-hidden"
	type="file"
	accept="image/png,image/jpeg,image/webp"
	multiple
	onchange={(e) => {
		const input = e.target as HTMLInputElement;
		lib.upload([...(input.files ?? [])], uploadFolder());
		input.value = '';
	}}
/>

{#if dragging}
	<div class="drop" aria-hidden="true"><Icon name="upload" size={48} /><span class="title-large">Drop to add to {heading}</span></div>
{/if}

{#if open}
	<MemeDialog meme={open} onclose={() => (open = null)} onchange={updated} ondelete={() => { open = null; lib.changed(); }} />
{/if}

<style>
	main {
		padding: 0 16px 96px;
	}
	.search {
		flex: 1;
		display: flex;
		align-items: center;
		gap: 12px;
		height: 48px;
		max-width: 720px;
		padding: 0 16px;
		border-radius: var(--md-sys-shape-corner-full);
		background: var(--md-sys-color-surface-container-highest);
		color: var(--md-sys-color-on-surface-variant);
	}
	.search input {
		flex: 1;
		min-width: 0;
		border: 0;
		background: transparent;
		color: var(--md-sys-color-on-surface);
		font: inherit;
		outline: none;
	}
	.heading {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 16px;
		padding: 8px 0 16px;
	}
	.muted {
		color: var(--md-sys-color-on-surface-variant);
	}
	.grid {
		columns: 160px;
		column-gap: 12px;
	}
	@media (min-width: 600px) {
		.grid {
			columns: 220px;
		}
	}
	.card {
		position: relative;
		break-inside: avoid;
		margin-bottom: 12px;
		border-radius: var(--md-sys-shape-corner-medium);
		overflow: hidden;
		background: var(--md-sys-color-surface-container);
	}
	.card.picked {
		outline: 3px solid var(--md-sys-color-primary);
		outline-offset: -3px;
	}
	.open {
		display: block;
		width: 100%;
		padding: 0;
		border: 0;
		background: none;
		cursor: pointer;
	}
	.open img {
		display: block;
		width: 100%;
		height: auto;
	}
	.caption {
		padding: 8px 12px;
		font-size: 12px;
		color: var(--md-sys-color-on-surface-variant);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.copy,
	.check {
		position: absolute;
		top: 8px;
		right: 8px;
		display: grid;
		place-items: center;
		width: 40px;
		height: 40px;
		border: 0;
		border-radius: 50%;
		background: var(--md-sys-color-primary);
		color: var(--md-sys-color-on-primary);
		box-shadow: var(--md-sys-elevation-1);
		cursor: pointer;
	}
	.check {
		width: 28px;
		height: 28px;
		background: var(--md-sys-color-surface);
		color: var(--md-sys-color-primary);
		border: 2px solid var(--md-sys-color-primary);
		pointer-events: none;
	}
	@media (hover: hover) {
		.copy {
			opacity: 0;
			transition: opacity 120ms;
		}
		.card:hover .copy,
		.copy:focus-visible {
			opacity: 1;
		}
	}
	.empty {
		padding: 48px 16px;
		text-align: center;
		border: 1px dashed var(--md-sys-color-outline-variant);
		border-radius: var(--md-sys-shape-corner-large);
	}
	.sentinel {
		min-height: 48px;
		display: grid;
		place-items: center;
	}
	.drop {
		position: fixed;
		inset: 0;
		z-index: 40;
		display: grid;
		place-content: center;
		justify-items: center;
		gap: 16px;
		background: color-mix(in srgb, var(--md-sys-color-primary-container) 85%, transparent);
		color: var(--md-sys-color-on-primary-container);
		pointer-events: none;
	}
	.bulk-bar {
		position: fixed;
		left: 16px;
		right: 16px;
		bottom: 16px;
		z-index: 20;
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 8px;
		padding: 8px 8px 8px 16px;
		border-radius: var(--md-sys-shape-corner-large);
		background: var(--md-sys-color-surface-container-highest);
		box-shadow: var(--md-sys-elevation-1);
	}
	.bulk-bar span {
		margin-right: auto;
	}
	@media (min-width: 840px) {
		.bulk-bar {
			left: 316px;
		}
	}
</style>
