// Editor state for one document. The server owns the document: every change is an API call
// that returns the new document, then the compiled SVG is fetched again. Changes run one at a
// time, each with the latest revision as If-Match, so quick edits never conflict with each
// other; a 409 means someone else changed it, and the document is reloaded.
import { api, errorText } from '#lib/api/client.js';
import type { components } from '#lib/api/schema.js';
import { lib } from '#lib/library.svelte.js';

// Fields with server defaults are optional in requests, but always set in responses.
export type Transform = components['schemas']['Transform'] & { rotation: number };
export type Canvas = components['schemas']['Canvas'] & { rotation: number; background: string | null };
export type Layer = components['schemas']['Layer'] & {
	id: string;
	name: string;
	visible: boolean;
	locked: boolean;
	opacity: number;
	transform: Transform;
};
export type Doc = Omit<components['schemas']['Document'], 'layers' | 'canvas'> & { layers: Layer[]; canvas: Canvas };

type Result = { data?: components['schemas']['Document']; error?: unknown; response: Response };

export class Editor {
	doc = $state<Doc | null>(null);
	svg = $state('');
	selected = $state<string | null>(null);
	busy = $state(false);
	/** Drawing on the canvas: pen or eraser strokes go into a drawing layer. */
	tool = $state<'select' | 'pen' | 'eraser'>('select');
	pen = $state({ color: '#e11d48', width: 8 });
	#queue: Promise<unknown> = Promise.resolve();

	constructor(public id: string) {}

	get layer(): Layer | undefined {
		return this.doc?.layers.find((l) => l.id === this.selected);
	}

	async load() {
		const { data, error } = await api.GET('/api/v1/documents/{id}', { params: { path: { id: this.id } } });
		if (error || !data) {
			lib.toast(errorText(error));
			return false;
		}
		this.doc = data as Doc;
		await this.refreshSvg();
		return true;
	}

	async refreshSvg() {
		const r = await fetch(`/api/v1/documents/${this.id}/svg`);
		if (r.ok) this.svg = await r.text();
	}

	/** Queues a change. `call` gets the revision to send as If-Match. */
	change(call: (ifMatch: Record<string, string>) => Promise<Result>): Promise<Doc | null> {
		const run = async (): Promise<Doc | null> => {
			if (!this.doc) return null;
			this.busy = true;
			try {
				const { data, error, response } = await call({ 'If-Match': String(this.doc.revision) });
				if (response.status === 409 && !String((error as { detail?: string })?.detail).startsWith('Nothing')) {
					lib.toast('The document changed elsewhere. Reloaded it.');
					await this.load();
					return null;
				}
				if (error || !data) {
					lib.toast(errorText(error));
					return null;
				}
				this.doc = data as Doc;
				if (this.selected && !data.layers.some((l) => l.id === this.selected)) this.selected = null;
				await this.refreshSvg();
				return this.doc;
			} finally {
				this.busy = false;
			}
		};
		const next = this.#queue.then(run, run);
		this.#queue = next;
		return next;
	}

	path(id = this.id) {
		return { params: { path: { id } } };
	}

	async addLayer(layer: Record<string, unknown>, index?: number) {
		let added: string | null = null;
		await this.change(async (headers) => {
			const r = await api.POST('/api/v1/documents/{id}/layers', {
				params: { path: { id: this.id }, query: { index } },
				headers,
				body: layer as never
			});
			added = r.data?.layer.id ?? null;
			return { data: r.data?.document, error: r.error, response: r.response };
		});
		if (added) {
			this.selected = added;
			this.tool = 'select';
		}
		return added;
	}

	patchLayer(layerId: string, patch: Record<string, unknown>) {
		return this.change((headers) =>
			api.PATCH('/api/v1/documents/{id}/layers/{layer_id}', {
				params: { path: { id: this.id, layer_id: layerId } },
				headers,
				body: patch as never
			})
		);
	}

	#timers = new Map<string, ReturnType<typeof setTimeout>>();
	/** For typing: waits until input pauses before sending. */
	patchLayerSoon(layerId: string, patch: Record<string, unknown>, key = 'text') {
		const k = `${layerId}:${key}`;
		clearTimeout(this.#timers.get(k));
		this.#timers.set(
			k,
			setTimeout(() => {
				this.#timers.delete(k);
				this.patchLayer(layerId, patch);
			}, 400)
		);
	}

	deleteLayer(layerId: string) {
		return this.change((headers) =>
			api.DELETE('/api/v1/documents/{id}/layers/{layer_id}', {
				params: { path: { id: this.id, layer_id: layerId } },
				headers
			})
		);
	}

	moveLayer(layerId: string, index: number) {
		return this.change((headers) =>
			api.POST('/api/v1/documents/{id}/layers/{layer_id}/move', {
				params: { path: { id: this.id, layer_id: layerId } },
				headers,
				body: { index }
			})
		);
	}

	canvas(patch: components['schemas']['CanvasPatch']) {
		return this.change((headers) =>
			api.PATCH('/api/v1/documents/{id}/canvas', { ...this.path(), headers, body: patch })
		);
	}

	undo() {
		return this.change((headers) => api.POST('/api/v1/documents/{id}/undo', { ...this.path(), headers }));
	}

	redo() {
		return this.change((headers) => api.POST('/api/v1/documents/{id}/redo', { ...this.path(), headers }));
	}

	async save(asNew = false) {
		await this.#queue;
		this.busy = true;
		const { data, error } = await api.POST('/api/v1/documents/{id}/save', {
			...this.path(),
			body: { as_new: asNew }
		});
		this.busy = false;
		if (error || !data) {
			lib.toast(errorText(error));
			return null;
		}
		if (this.doc && !this.doc.meme_id) this.doc.meme_id = data.meme.id;
		lib.toast(data.created ? `Saved as “${data.meme.title}”` : `Updated “${data.meme.title}”`);
		lib.changed();
		return data.meme;
	}

	/** Stores the document as a new template, or over `templateId`. */
	async saveAsTemplate(name: string | undefined, templateId?: string) {
		await this.#queue;
		this.busy = true;
		const { data, error } = await api.POST('/api/v1/documents/{id}/save-as-template', {
			...this.path(),
			body: { name, template_id: templateId }
		});
		this.busy = false;
		if (error || !data) {
			lib.toast(errorText(error));
			return null;
		}
		if (this.doc) this.doc.template_id = data.id;
		lib.toast(templateId ? `Updated the template “${data.name}”` : `Saved the template “${data.name}”`);
		return data;
	}
}

/** Opens the editor for a meme: its own document if it was made in the editor, else a new one. */
export async function editMeme(meme: { id: string; document_id?: string | null }) {
	if (meme.document_id) return meme.document_id;
	const { data, error } = await api.POST('/api/v1/documents', { body: { base_meme_id: meme.id } });
	if (error || !data) {
		lib.toast(errorText(error));
		return null;
	}
	return data.id;
}
