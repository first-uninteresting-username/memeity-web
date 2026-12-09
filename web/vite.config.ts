import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';
import { functionsMixins } from 'vite-plugin-functions-mixins';

// `npm run dev` proxies the API to a server on :8080 (`cargo run -p memeity-server`).
const api = 'http://127.0.0.1:8080';

export default defineConfig({
	// m3-svelte: keeps the minifier from rewriting light-dark(), which breaks the colors.
	build: { cssTarget: 'esnext' },
	plugins: [
		sveltekit({ adapter: adapter({ fallback: '200.html' }) }),
		// Compiles m3-svelte's CSS @function/@apply (app.css uses them too).
		functionsMixins({ deps: ['m3-svelte'] })
	],
	server: { proxy: { '/api': api, '/health': api } }
});
