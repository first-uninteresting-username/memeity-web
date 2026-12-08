// The only way the UI talks to the server: a typed client generated from docs/openapi.json.
// Auth is the HttpOnly session cookie, sent automatically for same-origin requests.
import createClient from 'openapi-fetch';
import type { components, paths } from './schema.js';

export const api = createClient<paths>({ baseUrl: '' });

export type Problem = components['schemas']['Problem'];

/** Human-readable message for a failed call. */
export function errorText(error: unknown): string {
	const p = error as Partial<Problem> | undefined;
	return p?.detail ?? 'Something went wrong. Is the server running?';
}
