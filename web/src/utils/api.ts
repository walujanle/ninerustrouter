/** API utility functions for making HTTP requests. */

const DEFAULT_HEADERS = {
	"Content-Type": "application/json",
};

/** Requests that hang longer than this are aborted; the router guard awaits
 * these on every dashboard navigation, so an unresponsive backend must fail
 * rather than leave the SPA blank. */
const DEFAULT_TIMEOUT_MS = 30_000;

type RequestOptions = RequestInit & {
	headers?: Record<string, string>;
	timeoutMs?: number;
};

/**
 * Concurrent identical GETs share one request. Two components mounting in the
 * same tick (a layout and its page, a page and its child) otherwise fire the
 * same request twice and the second response races the first.
 */
const inflight = new Map<string, Promise<unknown>>();

/** The dashboard sends `error` as text; `/v1` sends `{ error: { message } }`. */
function errorMessage(data: unknown, status: number): string {
	const error = (data as { error?: unknown } | null)?.error;
	if (typeof error === "string" && error) return error;
	const message = (error as { message?: unknown } | undefined)?.message;
	return typeof message === "string"
		? message
		: `The server answered ${status}.`;
}

async function handleResponse(response: Response): Promise<unknown> {
	const text = await response.text();
	let data: unknown = null;
	if (text) {
		try {
			data = JSON.parse(text);
		} catch {
			data = { error: text };
		}
	}
	if (!response.ok) {
		const error = new Error(errorMessage(data, response.status)) as Error & {
			status?: number;
			data?: unknown;
		};
		error.status = response.status;
		error.data = data;
		throw error;
	}
	return data;
}

async function request(
	url: string,
	options: RequestOptions,
	init: RequestInit,
): Promise<unknown> {
	const { timeoutMs = DEFAULT_TIMEOUT_MS, headers, signal, ...rest } = options;
	const controller = new AbortController();
	const abort = () => controller.abort(signal?.reason);
	if (signal?.aborted) abort();
	else signal?.addEventListener("abort", abort, { once: true });
	// A reason, because an `AbortError` means the caller cancelled and is not shown.
	const timer = setTimeout(
		() => controller.abort(new Error("The server did not answer in time.")),
		timeoutMs,
	);
	try {
		const response = await fetch(url, {
			...init,
			...rest,
			headers: { ...DEFAULT_HEADERS, ...headers },
			signal: controller.signal,
		});
		return await handleResponse(response);
	} finally {
		clearTimeout(timer);
		signal?.removeEventListener("abort", abort);
	}
}

export async function get(
	url: string,
	options: RequestOptions = {},
): Promise<unknown> {
	// Per-call cancellation, headers and other fetch options need their own
	// request. Sharing one by URL could abort or return data to the wrong caller.
	if (Object.keys(options).length > 0)
		return request(url, options, { method: "GET" });

	const existing = inflight.get(url);
	if (existing) return existing;

	const pending = request(url, options, { method: "GET" }).finally(() => {
		inflight.delete(url);
	});

	inflight.set(url, pending);
	return pending;
}

export async function post(
	url: string,
	data: unknown,
	options: RequestOptions = {},
): Promise<unknown> {
	return request(url, options, {
		method: "POST",
		body: JSON.stringify(data),
	});
}

export async function put(
	url: string,
	data: unknown,
	options: RequestOptions = {},
): Promise<unknown> {
	return request(url, options, {
		method: "PUT",
		body: JSON.stringify(data),
	});
}

export async function del(
	url: string,
	options: RequestOptions = {},
): Promise<unknown> {
	return request(url, options, { method: "DELETE" });
}

export async function patch(
	url: string,
	data: unknown,
	options: RequestOptions = {},
): Promise<unknown> {
	return request(url, options, {
		method: "PATCH",
		body: JSON.stringify(data),
	});
}
