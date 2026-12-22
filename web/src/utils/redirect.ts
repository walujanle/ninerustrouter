/** The dashboard page to open after signing in. Anything else is ignored. */
export function dashboardRedirect(target: unknown): string {
	return typeof target === "string" && /^\/dashboard(?:[/?#]|$)/.test(target)
		? target
		: "/dashboard";
}
