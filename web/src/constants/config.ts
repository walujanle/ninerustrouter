import pkg from "../../package.json";

export const APP_CONFIG = {
	name: "NineRustRouter",
	version: pkg.version,
};

const DEFAULT_PORT = 20129;

// Follow numeric listener addresses, including bracketed IPv6. Keep a
// reverse proxy's DNS name out of locally generated tool configurations.
export function localEndpoint(): string {
	const { hostname, origin, port } = window.location;
	if (hostname.startsWith("[") || /^\d+\.\d+\.\d+\.\d+$/.test(hostname))
		return origin;
	return `http://127.0.0.1:${port || DEFAULT_PORT}`;
}

export const THEME_CONFIG = {
	storageKey: "theme",
	defaultTheme: "system" as "light" | "dark" | "system",
};

export const CONSOLE_LOG_CONFIG = {
	maxLines: 200,
};

// Client-side store TTL: how long fetched data stays fresh before re-fetching
export const CLIENT_STORE_TTL_MS = 60000;
