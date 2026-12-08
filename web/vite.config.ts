import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

// `npm run dev` proxies the API to a server on :8080 (`cargo run -p memeity-server`).
const api = 'http://127.0.0.1:8080';

export default defineConfig({
	plugins: [sveltekit({ adapter: adapter({ fallback: '200.html' }) })],
	server: { proxy: { '/api': api, '/health': api } }
});
