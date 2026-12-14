<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { api, errorText } from '#lib/api/client.js';
	import MemeDialog from '#lib/components/MemeDialog.svelte';
	import TopBar from '#lib/components/TopBar.svelte';
	import { icons } from '#lib/icons.js';
	import { lib, type Meme, type Sort } from '#lib/library.svelte.js';
	import { Button, Dialog, FAB, Icon, SelectOutlined, TextFieldOutlined } from 'm3-svelte';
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
	let linkOpen = $state(false);
	let link = $state('');

	/** A pasted or dropped http(s) link, if that's what the text is. */
	const asLink = (text: string | undefined) => {
		const t = text?.trim() ?? '';
		return /^https?:\/\/\S+$/.test(t) ? t : null;
	};
	let sentinel: HTMLElement;

	const heading = $derived(lib.viewName(params));

	/** The same view as a swipeable feed, shuffled. */
	const feedHref = $derived.by(() => {
		const u = new URLSearchParams();
		for (const k of ['q', 'folder', 'tag', 'fav']) {
			const v = params.get(k);
			if (v) u.set(k, v);
		}
		return `/feed${u.size ? `?${u}` : ''}`;
	});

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

	/** What the service worker did with something shared from another app (PWA share target). */
	function sharedMessage(status: string) {
		const [kind, ...rest] = status.split(':');
		if (kind === 'done') {
			const [added, existing, skipped] = rest.map(Number);
			const parts = [];
			if (added) parts.push(`${added} added`);
			if (existing) parts.push(`${existing} already in the library`);
			if (skipped) parts.push(`${skipped} skipped`);
			return parts.join(', ') || 'Nothing added';
		}
		if (kind === 'login') return 'Log in, then share again.';
		if (kind === 'nothing') return 'Nothing to add: share an image, or a link to a post.';
		return rest.join(':') || 'Sharing to memeity failed.';
	}

	onMount(() => {
		const shared = page.url.searchParams.get('shared');
		if (shared) {
			lib.toast(sharedMessage(shared));
			goto(query({ shared: null }), { replaceState: true });
			lib.changed();
		}
		const io = new IntersectionObserver((entries) => {
			if (entries[0].isIntersecting && cursor) load(false);
		}, { rootMargin: '600px' });
		io.observe(sentinel);

		// Paste an image anywhere (outside text fields) to upload it.
		const onPaste = (e: ClipboardEvent) => {
			const target = e.target;
			if (target instanceof Element && target.closest('input, textarea, [contenteditable]')) return;
			const files = [...(e.clipboardData?.files ?? [])].filter((f) => f.type.startsWith('image/'));
			if (!files.length) {
				// A link to a post: save its pictures.
				const url = asLink(e.clipboardData?.getData('text/plain'));
				if (url) {
					e.preventDefault();
					lib.importLink(url, uploadFolder());
				}
				return;
			}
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
		if (files.length) return lib.upload(files, uploadFolder());
		const url = asLink(e.dataTransfer?.getData('text/uri-list').split('\n')[0]);
		// A thumbnail dragged within memeity isn't a post to import.
		if (url && !url.startsWith(location.origin)) lib.importLink(url, uploadFolder());
	}

	function onDragOver(e: DragEvent) {
		const types = e.dataTransfer?.types ?? [];
		if (!types.includes('Files') && !types.includes('text/uri-list')) return;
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

	const sortOptions = $derived([
		{ text: q ? 'Best match' : 'Default order', value: '' },
		{ text: 'Newest', value: 'newest' },
		{ text: 'Oldest', value: 'oldest' },
		{ text: 'Most copied', value: 'most_copied' },
		{ text: 'Title', value: 'title' },
		{ text: 'Shuffled', value: 'random' }
	]);
	const moveOptions = $derived([
		{ text: 'Move to…', value: '' },
		{ text: 'Library (top level)', value: 'root' },
		...lib.folders.map((f) => ({ text: f.path, value: f.id }))
	]);
	const tagOptions = $derived([{ text: 'Add tag…', value: '' }, ...lib.tags.map((t) => ({ text: t.name, value: t.id }))]);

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

<TopBar>
	<label class="search">
		<Icon icon={icons.search} />
		<span class="visually-hidden">Search memes</span>
		<input type="search" placeholder="Search text, titles, #tags" bind:value={search} oninput={onSearch} />
	</label>
	<Button variant="text" iconType="full" aria-label="Scroll through these memes" title="Scroll through these memes, shuffled" disabled={!total} onclick={() => goto(feedHref)}>
		<Icon icon={icons.feed} />
	</Button>
	<Button variant="text" iconType="full" aria-label="Import from a link" title="Import from a link (X, Reddit, Bluesky, Imgur)" onclick={() => (linkOpen = true)}>
		<Icon icon={icons.link} />
	</Button>
	<Button
		variant={selecting ? 'tonal' : 'text'}
		iconType="full"
		aria-label="Select memes"
		aria-pressed={selecting}
		title="Select"
		onclick={() => {
			selecting = !selecting;
			selected = new Set();
		}}><Icon icon={icons.select} /></Button
	>
</TopBar>

<main>
	<div class="heading">
		<div>
			<h1 class="title-large">{heading}</h1>
			<p class="body-medium muted">
				{total} {total === 1 ? 'meme' : 'memes'}{#if lib.ocrPending}{` · reading text in ${lib.ocrPending} ${lib.ocrPending === 1 ? 'image' : 'images'}…`}{/if}
			</p>
		</div>
		<SelectOutlined
			label="Sort"
			options={sortOptions}
			value={sort ?? ''}
			onchange={(e) => goto(query({ sort: (e.target as HTMLSelectElement).value }), { reset: false })}
		/>
	</div>

	{#if failed}
		<p class="error-banner" role="alert">{failed}</p>
	{:else if !loading && items.length === 0}
		<section class="empty">
			<p class="title-medium">{q || tag || fav ? 'Nothing matches' : 'No memes here yet'}</p>
			<p class="body-medium muted">
				{q || tag || fav ? 'Try another search.' : 'Upload, drop or paste images, or paste a link to a post, to add them.'}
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
					<span class="check" aria-hidden="true">{#if selected.has(m.id)}<Icon icon={icons.check} size={18} />{/if}</span>
				{:else}
					<span class="copy">
						<FAB size="small" color="primary" elevation="lowered" icon={icons.copy} aria-label="Copy {m.title}" title="Copy" onclick={() => lib.copy(m)} />
					</span>
				{/if}
				<div class="caption">{m.title}</div>
			</div>
		{/each}
	</div>
	<div bind:this={sentinel} class="sentinel">{#if loading}<span class="muted body-medium">Loading…</span>{/if}</div>
</main>

{#if selecting && selected.size}
	<div class="bulk-bar" role="toolbar" aria-label="Selected memes">
		<span class="label-large count">{selected.size} selected</span>
		<SelectOutlined label="Folder" options={moveOptions} value="" onchange={onBulkMove} />
		{#if lib.tags.length}
			<SelectOutlined label="Tag" options={tagOptions} value="" onchange={onBulkTag} />
		{/if}
		<Button variant="text" iconType="full" aria-label="Favorite" title="Favorite" onclick={() => bulk({ action: 'favorite', value: true })}><Icon icon={icons.star} /></Button>
		<Button variant="text" iconType="full" aria-label="Read text again" title="Read text again" onclick={() => bulk({ action: 'ocr' })}><Icon icon={icons.refresh} /></Button>
		<Button variant="text" iconType="full" aria-label="Move to trash" title="Move to trash" onclick={() => bulk({ action: 'trash' })}><Icon icon={icons.delete} /></Button>
	</div>
{:else}
	<div class="fab"><FAB color="primary-container" size="normal" icon={icons.upload} text="Upload" onclick={() => fileInput.click()} /></div>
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

<Dialog headline="Import from a link" icon={icons.link} bind:open={linkOpen}>
	<form
		id="import-link"
		class="link-form"
		onsubmit={(e) => {
			e.preventDefault();
			const url = link.trim();
			if (!url) return;
			linkOpen = false;
			link = '';
			lib.importLink(url, uploadFolder());
		}}
	>
		<TextFieldOutlined label="Link to a post" type="url" bind:value={link} required />
		<p class="body-small muted">
			A post on X, Reddit or Bluesky, or an Imgur image. Every picture in it is saved at full size, named after the post.
			You can also paste a link anywhere in the library.
		</p>
	</form>
	{#snippet buttons()}
		<Button variant="text" onclick={() => (linkOpen = false)}>Cancel</Button>
		<Button form="import-link" disabled={!link.trim()}>Import</Button>
	{/snippet}
</Dialog>

{#if dragging}
	<div class="drop" aria-hidden="true"><Icon icon={icons.upload} size={48} /><span class="title-large">Drop to add to {heading}</span></div>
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
		border-radius: var(--m3-shape-full);
		background: var(--m3c-surface-container-high);
		color: var(--m3c-on-surface-variant);
	}
	.search input {
		flex: 1;
		min-width: 0;
		border: 0;
		background: transparent;
		color: var(--m3c-on-surface);
		@apply --m3-body-large;
		outline: none;
	}
	.heading {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 16px;
		padding: 8px 0 16px;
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
		border-radius: var(--m3-shape-medium);
		overflow: hidden;
		background: var(--m3c-surface-container);
	}
	.card.picked {
		outline: 3px solid var(--m3c-primary);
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
		@apply --m3-body-small;
		color: var(--m3c-on-surface-variant);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.copy {
		position: absolute;
		top: 8px;
		right: 8px;
	}
	.check {
		position: absolute;
		top: 8px;
		right: 8px;
		display: grid;
		place-items: center;
		width: 28px;
		height: 28px;
		border-radius: 50%;
		background: var(--m3c-surface);
		color: var(--m3c-primary);
		border: 2px solid var(--m3c-primary);
		pointer-events: none;
	}
	.card.picked .check {
		background: var(--m3c-primary);
		color: var(--m3c-on-primary);
	}
	.link-form {
		display: flex;
		flex-direction: column;
		gap: 8px;
		width: min(480px, 80vw);
		--m3v-background: var(--m3c-surface-container-high);
	}
	.link-form > :global(.m3-container) {
		width: 100%;
	}
	.fab {
		position: fixed;
		right: 16px;
		bottom: 16px;
		z-index: 20;
	}
	@media (hover: hover) {
		.copy {
			opacity: 0;
			transition: opacity 120ms;
		}
		.card:hover .copy,
		.copy:focus-within {
			opacity: 1;
		}
	}
	.empty {
		padding: 48px 16px;
		text-align: center;
		border: 1px dashed var(--m3c-outline-variant);
		border-radius: var(--m3-shape-large);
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
		background: --translucent(var(--m3c-primary-container), 0.85);
		color: var(--m3c-on-primary-container);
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
		border-radius: var(--m3-shape-large);
		background: var(--m3c-surface-container-highest);
		--m3v-background: var(--m3c-surface-container-highest);
		box-shadow: var(--m3-elevation-2);
	}
	.bulk-bar .count {
		margin-right: auto;
	}
	@media (min-width: 840px) {
		.bulk-bar {
			left: 316px;
		}
	}
</style>
