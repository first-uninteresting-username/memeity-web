// Shared UI state: folders, tags, the drawer, OCR progress, and actions that more than
// one screen uses (upload, copy). All data comes from the API.
import { api, errorText } from '#lib/api/client.js';
import type { components } from '#lib/api/schema.js';
import { snackbar } from 'm3-svelte';

export type Meme = components['schemas']['Meme'];
export type Folder = components['schemas']['Folder'];
export type Tag = components['schemas']['Tag'];
export type UploadResult = components['schemas']['UploadResult'];
export type Sort = components['schemas']['Sort'];

class Library {
	folders = $state<Folder[]>([]);
	tags = $state<Tag[]>([]);
	drawerOpen = $state(false);
	/** Bumped after changes that should reload the meme grid. */
	version = $state(0);
	/** OCR jobs waiting or running (0 when idle). */
	ocrPending = $state(0);
	/** Size of the current OCR batch (the most seen pending at once), for a progress bar. */
	ocrBatch = $state(0);
	#polling = false;

	async refresh() {
		const [f, t] = await Promise.all([api.GET('/api/v1/folders'), api.GET('/api/v1/tags')]);
		if (f.data) this.folders = f.data;
		if (t.data) this.tags = t.data;
	}

	changed() {
		this.version++;
		this.refresh();
		this.watchJobs();
	}

	/**
	 * Polls the job queue while OCR has work, so the UI can show progress. When the queue
	 * drains, the grid reloads (new text is now searchable).
	 */
	async watchJobs() {
		if (this.#polling) return;
		this.#polling = true;
		try {
			let was = 0;
			for (;;) {
				const { data } = await api.GET('/api/v1/jobs', { params: { query: { limit: 1 } } });
				const now = data ? data.queued + data.running : 0;
				this.ocrPending = now;
				this.ocrBatch = Math.max(this.ocrBatch, now);
				if (now === 0) {
					this.ocrBatch = 0;
					if (was > 0) {
						this.version++;
					}
					return;
				}
				was = now;
				await new Promise((r) => setTimeout(r, 2000));
			}
		} finally {
			this.#polling = false;
		}
	}

	/** Shows a message in the snackbar. */
	toast(text: string) {
		snackbar(text);
	}

	folderName(id: string | null | undefined) {
		return this.folders.find((f) => f.id === id)?.path ?? 'Library';
	}

	/** The name of a library view (`fav`, `tag`, `folder`, `q` in the URL). */
	viewName(params: { get(key: string): string | null }) {
		const tag = params.get('tag');
		const folder = params.get('folder');
		if (params.get('fav') === '1') return 'Favorites';
		if (tag) return `#${this.tags.find((t) => t.id === tag)?.name ?? 'tag'}`;
		if (folder) return this.folderName(folder);
		if (params.get('q')) return 'Search';
		return 'All memes';
	}

	/** Uploads files into a folder and reports the outcome in the snackbar. */
	async upload(files: File[], folderId: string | null) {
		const images = files.filter((f) => f.size > 0);
		if (!images.length) return;
		this.toast(`Uploading ${images.length} ${images.length === 1 ? 'image' : 'images'}…`);
		const form = new FormData();
		if (folderId) form.append('folder_id', folderId);
		for (const f of images) form.append('file', f, f.name || 'pasted image.png');
		const { data, error } = await api.POST('/api/v1/memes', {
			body: {} as never,
			bodySerializer: () => form
		});
		if (error || !data) return this.toast(errorText(error));
		this.report(data);
	}

	/** Saves every picture in a post on X, Reddit, Bluesky or Imgur (the server fetches it). */
	async importLink(url: string, folderId: string | null) {
		this.toast('Fetching the post…');
		const { data, error } = await api.POST('/api/v1/memes/import', { body: { url, folder_id: folderId } });
		if (error || !data) return this.toast(errorText(error));
		this.report(data);
	}

	/** Sums up upload results in the snackbar. */
	report(data: UploadResult[]) {
		const count = (s: UploadResult['status']) => data.filter((r) => r.status === s).length;
		const parts = [];
		if (count('created')) parts.push(`${count('created')} added`);
		if (count('duplicate')) parts.push(`${count('duplicate')} already in the library`);
		const rejected = data.filter((r) => r.status === 'rejected');
		if (rejected.length) parts.push(`${rejected.length} skipped (${rejected[0].error})`);
		this.toast(parts.join(', ') || 'Nothing added');
		this.changed();
	}

	/** Puts the image on the clipboard (as PNG, converted by the server) and counts the copy. */
	async copy(meme: Meme) {
		try {
			// Pass a promise so Safari-style user-activation rules are satisfied.
			const blob = fetch(`${meme.file_url}?format=png`).then((r) => {
				if (!r.ok) throw new Error(`HTTP ${r.status}`);
				return r.blob();
			});
			await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]);
			await api.POST('/api/v1/memes/{id}/copied', { params: { path: { id: meme.id } } });
			meme.times_copied++;
			this.toast('Copied');
		} catch {
			this.toast('Your browser blocked copying images. Use the download link instead.');
		}
	}
}

export const lib = new Library();
