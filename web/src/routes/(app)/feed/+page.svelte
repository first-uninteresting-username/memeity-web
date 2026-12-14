<script lang="ts">
	// A full-screen feed of one library view (all memes, favorites, a folder, a tag or a
	// search), one meme per screen in a random order (GET /memes?sort=random): swipe or
	// scroll to the next. Each meme can be favorited, shared, copied and given notes.
	import { afterNavigate, goto } from '$app/navigation';
	import { page } from '$app/state';
	import { api, errorText } from '#lib/api/client.js';
	import ShareDialog from '#lib/components/ShareDialog.svelte';
	import { icons } from '#lib/icons.js';
	import { lib, type Meme } from '#lib/library.svelte.js';
	import { Button, Dialog, Icon, TextFieldOutlinedMultiline } from 'm3-svelte';
	import { untrack } from 'svelte';

	const params = $derived(page.url.searchParams);
	const q = $derived(params.get('q') ?? '');
	const folder = $derived(params.get('folder'));
	const tag = $derived(params.get('tag'));
	const fav = $derived(params.get('fav') === '1');
	const heading = $derived(lib.viewName(params));

	let items = $state<Meme[]>([]);
	let total = $state(0);
	let cursor = $state<string | null>(null);
	let loading = $state(false);
	let failed = $state('');
	let current = $state(0);
	let scroller = $state<HTMLElement>();
	const meme = $derived(items[current] as Meme | undefined);

	let sharing = $state(false);
	let notesOpen = $state(false);
	let notes = $state('');
	let saving = $state(false);
	/** Where the back button goes when the feed wasn't opened from inside the app. */
	let cameFromApp = false;
	afterNavigate(({ from }) => {
		if (from) cameFromApp = true;
	});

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
					sort: 'random',
					cursor: reset ? undefined : (cursor ?? undefined),
					limit: 20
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

	// A new view starts a new shuffle at the top.
	$effect(() => {
		void [q, folder, tag, fav];
		untrack(() => {
			current = 0;
			scroller?.scrollTo({ top: 0 });
			load(true);
		});
	});

	function onScroll() {
		if (!scroller) return;
		current = Math.min(items.length - 1, Math.max(0, Math.round(scroller.scrollTop / scroller.clientHeight)));
		// Fetch the next page a few memes before the end.
		if (cursor && current >= items.length - 5) load(false);
	}

	function back() {
		if (cameFromApp) history.back();
		else {
			const u = new URLSearchParams(params.toString());
			goto(`/${u.size ? `?${u}` : ''}`);
		}
	}

	async function save(m: Meme, patch: { favorite?: boolean; notes?: string }) {
		const { data, error } = await api.PATCH('/api/v1/memes/{id}', { params: { path: { id: m.id } }, body: patch });
		if (error || !data) {
			lib.toast(errorText(error));
			return false;
		}
		const i = items.findIndex((x) => x.id === m.id);
		if (i >= 0) items[i] = data;
		return true;
	}

	async function toggleFavorite(m: Meme) {
		const on = !m.favorite;
		if (await save(m, { favorite: on })) lib.toast(on ? 'Added to favorites' : 'Removed from favorites');
	}

	/** Double-tapping a meme favorites it (it never un-favorites, like a like). */
	function onDoubleClick(m: Meme) {
		if (!m.favorite) toggleFavorite(m);
	}

	function editNotes() {
		if (!meme) return;
		notes = meme.notes;
		notesOpen = true;
	}

	async function saveNotes(e: SubmitEvent) {
		e.preventDefault();
		if (!meme) return;
		saving = true;
		const ok = notes.trim() === meme.notes.trim() || (await save(meme, { notes }));
		saving = false;
		if (ok) notesOpen = false;
	}
</script>

<div class="feed-page">
	<header class="bar">
		<Button variant="text" iconType="full" aria-label="Back to the library" title="Back" onclick={back}><Icon icon={icons.back} /></Button>
		<div class="where">
			<span class="title-medium">{heading}</span>
			<span class="body-small">{total ? `Shuffled · ${total} ${total === 1 ? 'meme' : 'memes'}` : 'Shuffled'}</span>
		</div>
		<Button variant="text" iconType="full" aria-label="Shuffle again" title="Shuffle again" onclick={() => { current = 0; scroller?.scrollTo({ top: 0 }); load(true); }}>
			<Icon icon={icons.refresh} />
		</Button>
	</header>

	<div class="feed" bind:this={scroller} onscroll={onScroll} tabindex="-1">
		{#each items as m, i (m.id)}
			<section class="slide" aria-label={m.title} aria-current={i === current ? 'true' : undefined}>
				<!-- Images near the visible one load; the rest wait. -->
				<button class="picture" ondblclick={() => onDoubleClick(m)} aria-label="Double-tap to favorite {m.title}">
					{#if Math.abs(i - current) <= 2}
						<img
							src={m.width > 640 ? `${m.thumb_url}?w=640` : m.file_url}
							srcset={m.width > 640 ? `${m.thumb_url}?w=640 640w, ${m.file_url} ${m.width}w` : undefined}
							sizes="100vw"
							alt={m.title}
							width={m.width}
							height={m.height}
							decoding="async"
						/>
					{/if}
				</button>
				<div class="info">
					<p class="title-medium title">{m.title}</p>
					{#if m.notes}<p class="body-medium notes">{m.notes}</p>{/if}
					{#if m.tags.length}
						<p class="tags label-medium">{#each m.tags as t (t.id)}<span>#{t.name}</span>{/each}</p>
					{/if}
				</div>
				<div class="actions">
					<button class="action" aria-pressed={m.favorite} aria-label={m.favorite ? 'Remove from favorites' : 'Add to favorites'} onclick={() => toggleFavorite(m)}>
						<span class="icon" class:on={m.favorite}><Icon icon={m.favorite ? icons.star : icons.starOutline} size={28} /></span>
						<span class="label-small">Favorite</span>
					</button>
					<button class="action" aria-label="Share a link" onclick={() => { current = i; sharing = true; }}>
						<span class="icon"><Icon icon={icons.share} size={28} /></span>
						<span class="label-small">Share</span>
					</button>
					<button class="action" aria-label="Notes" onclick={() => { current = i; editNotes(); }}>
						<span class="icon"><Icon icon={icons.notes} size={28} /></span>
						<span class="label-small">Notes</span>
					</button>
					<button class="action" aria-label="Copy the image" onclick={() => lib.copy(m)}>
						<span class="icon"><Icon icon={icons.copy} size={28} /></span>
						<span class="label-small">Copy</span>
					</button>
				</div>
			</section>
		{/each}

		{#if failed}
			<section class="slide message"><p class="error-banner" role="alert">{failed}</p></section>
		{:else if !loading && items.length === 0}
			<section class="slide message">
				<p class="title-medium">Nothing here to scroll through</p>
				<Button variant="tonal" onclick={back}>Back to the library</Button>
			</section>
		{:else if !cursor && items.length > 0}
			<section class="slide message end">
				<p class="title-medium">That’s all {total} {total === 1 ? 'meme' : 'memes'}</p>
				<Button variant="tonal" iconType="left" onclick={() => { current = 0; scroller?.scrollTo({ top: 0 }); load(true); }}>
					<Icon icon={icons.refresh} />Shuffle again
				</Button>
			</section>
		{/if}
	</div>
</div>

{#if meme}
	<ShareDialog memeId={meme.id} title={meme.title} bind:open={sharing} />
{/if}

<Dialog headline="Notes" icon={icons.notes} bind:open={notesOpen}>
	<form id="feed-notes" class="notes-form" onsubmit={saveNotes}>
		<TextFieldOutlinedMultiline label="Notes" bind:value={notes} />
		<p class="body-small muted">Notes are searchable.</p>
	</form>
	{#snippet buttons()}
		<Button variant="text" onclick={() => (notesOpen = false)}>Cancel</Button>
		<Button form="feed-notes" disabled={saving}>Save</Button>
	{/snippet}
</Dialog>

<style>
	.feed-page {
		position: relative;
		height: 100dvh;
		background: #000;
		color: #fff;
		overflow: hidden;
	}
	.bar {
		position: absolute;
		inset: 0 0 auto 0;
		z-index: 2;
		display: flex;
		align-items: center;
		gap: 4px;
		padding: 8px;
		background: linear-gradient(rgb(0 0 0 / 0.6), transparent);
		--m3c-on-surface-variant: #fff;
		--m3c-primary: #fff;
		color: #fff;
	}
	.where {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
	}
	.where > span {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.feed {
		height: 100%;
		overflow-y: auto;
		scroll-snap-type: y mandatory;
		overscroll-behavior: contain;
		scrollbar-width: none;
		outline: none;
	}
	.feed::-webkit-scrollbar {
		display: none;
	}
	.slide {
		position: relative;
		height: 100%;
		scroll-snap-align: start;
		scroll-snap-stop: always;
		display: grid;
		place-items: center;
	}
	.picture {
		display: grid;
		place-items: center;
		width: 100%;
		height: 100%;
		padding: 64px 0 0;
		border: 0;
		background: none;
		touch-action: manipulation;
		cursor: default;
	}
	.picture img {
		display: block;
		max-width: 100%;
		max-height: 100%;
		width: auto;
		height: auto;
		object-fit: contain;
		user-select: none;
	}
	.info {
		position: absolute;
		left: 0;
		right: 0;
		bottom: 0;
		padding: 48px 88px 20px 16px;
		background: linear-gradient(transparent, rgb(0 0 0 / 0.7));
		pointer-events: none;
	}
	.info p {
		margin: 0;
		text-shadow: 0 1px 2px rgb(0 0 0 / 0.8);
	}
	.title {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.notes {
		margin-top: 4px !important;
		display: -webkit-box;
		-webkit-line-clamp: 3;
		line-clamp: 3;
		-webkit-box-orient: vertical;
		overflow: hidden;
		white-space: pre-line;
	}
	.tags {
		display: flex;
		flex-wrap: wrap;
		gap: 8px;
		margin-top: 6px !important;
		opacity: 0.85;
	}
	.actions {
		position: absolute;
		right: 8px;
		bottom: 24px;
		display: flex;
		flex-direction: column;
		gap: 16px;
	}
	.action {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 4px;
		width: 64px;
		padding: 0;
		border: 0;
		background: none;
		color: #fff;
		cursor: pointer;
		text-shadow: 0 1px 2px rgb(0 0 0 / 0.8);
	}
	.action .icon {
		display: grid;
		place-items: center;
		width: 48px;
		height: 48px;
		border-radius: 50%;
		background: rgb(0 0 0 / 0.35);
		transition: transform 120ms;
	}
	.action:active .icon {
		transform: scale(0.9);
	}
	.action .icon.on {
		color: #ffd54f;
	}
	.action:focus-visible .icon {
		outline: 2px solid #fff;
		outline-offset: 2px;
	}
	.message {
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		gap: 16px;
		padding: 16px;
		text-align: center;
	}
	.message p {
		margin: 0;
	}
	.notes-form {
		display: flex;
		flex-direction: column;
		gap: 8px;
		width: min(480px, 80vw);
		--m3v-background: var(--m3c-surface-container-high);
	}
	.notes-form > :global(.m3-container) {
		width: 100%;
	}
	.notes-form p {
		margin: 0;
	}
</style>
