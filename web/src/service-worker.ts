// The PWA's service worker. It does one thing: receive images and links shared to memeity
// from other apps (the manifest's share_target posts them to /share-target), upload them
// through the API, and open the library. Nothing is cached, so the app is always current.
/// <reference no-default-lib="true"/>
/// <reference lib="esnext" />
/// <reference lib="webworker" />
/// <reference types="@sveltejs/kit" />

const sw = self as unknown as ServiceWorkerGlobalScope;

sw.addEventListener('install', () => sw.skipWaiting());
sw.addEventListener('activate', (e) => e.waitUntil(sw.clients.claim()));

/** The first http(s) link in shared text, if any. */
function findLink(...texts: (FormDataEntryValue | null)[]): string | null {
	for (const t of texts) {
		if (typeof t !== 'string') continue;
		const m = t.match(/https?:\/\/\S+/);
		if (m) return m[0];
	}
	return null;
}

/** Uploads what was shared; returns a short status for the library page. */
async function receive(request: Request): Promise<string> {
	const form = await request.formData();
	const files = form.getAll('file').filter((f): f is File => f instanceof File && f.size > 0);
	let response: Response;
	if (files.length) {
		const body = new FormData();
		files.forEach((f, i) => body.append('file', f, f.name || `shared ${i + 1}.png`));
		response = await fetch('/api/v1/memes', { method: 'POST', body });
	} else {
		const url = findLink(form.get('url'), form.get('text'), form.get('title'));
		if (!url) return 'nothing';
		response = await fetch('/api/v1/memes/import', {
			method: 'POST',
			headers: { 'content-type': 'application/json' },
			body: JSON.stringify({ url })
		});
	}
	if (response.status === 401) return 'login';
	if (!response.ok) {
		const problem = await response.json().catch(() => null);
		return `error:${problem?.detail ?? response.status}`;
	}
	const results: { status: string }[] = await response.json();
	const added = results.filter((r) => r.status === 'created').length;
	const existing = results.filter((r) => r.status === 'duplicate').length;
	const skipped = results.length - added - existing;
	return `done:${added}:${existing}:${skipped}`;
}

sw.addEventListener('fetch', (event) => {
	const url = new URL(event.request.url);
	if (event.request.method !== 'POST' || url.origin !== sw.location.origin || url.pathname !== '/share-target') return;
	event.respondWith(
		receive(event.request)
			.catch(() => 'error:Couldn’t reach the server.')
			.then((status) => Response.redirect(`/?shared=${encodeURIComponent(status)}`, 303))
	);
});
