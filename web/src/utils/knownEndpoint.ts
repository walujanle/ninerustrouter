/**
 * Whether a config file points at this server. Parsed hosts are compared, so a
 * hostname that merely contains "localhost" does not match.
 */
export function matchKnownEndpoint(currentUrl: string): boolean {
	try {
		const { protocol, hostname, origin } = new URL(currentUrl);
		if (protocol !== "http:" && protocol !== "https:") return false;
		return (
			["localhost", "127.0.0.1", "0.0.0.0", "[::1]"].includes(hostname) ||
			(typeof window !== "undefined" && origin === window.location.origin)
		);
	} catch {
		return false;
	}
}
