import pkg from "../../package.json";

// App configuration
export const APP_CONFIG = {
	name: "NineRustRouter",
	description: "AI Infrastructure Management",
	version: pkg.version,
};

// Updater configuration. Only the port is read now that the update prompt has
// no in-app install flow; the rest went with the npm channel.
export const UPDATER_CONFIG = {
	appPort: 20129,
};

// Follow numeric listener addresses, including bracketed IPv6. Keep a
// reverse proxy's DNS name out of locally generated tool configurations.
export function localEndpoint(): string {
	if (typeof window === "undefined")
		return `http://127.0.0.1:${UPDATER_CONFIG.appPort}`;
	const { hostname, origin, port } = window.location;
	if (hostname.startsWith("[") || /^\d+\.\d+\.\d+\.\d+$/.test(hostname))
		return origin;
	return `http://127.0.0.1:${port || UPDATER_CONFIG.appPort}`;
}

// Theme configuration
export const THEME_CONFIG = {
	storageKey: "theme",
	defaultTheme: "system" as "light" | "dark" | "system",
};

// Subscription
export const SUBSCRIPTION_CONFIG = {
	price: 1.0,
	currency: "USD",
	interval: "month",
	planName: "Pro Plan",
};

// API endpoints
export const API_ENDPOINTS = {
	users: "/api/users",
	providers: "/api/providers",
	payments: "/api/payments",
	auth: "/api/auth",
};

export const CONSOLE_LOG_CONFIG = {
	maxLines: 200,
	pollIntervalMs: 1000,
};

// Client-side store TTL: how long fetched data stays fresh before re-fetching
export const CLIENT_STORE_TTL_MS = 60000;
