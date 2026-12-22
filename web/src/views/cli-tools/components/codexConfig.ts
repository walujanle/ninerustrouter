export interface CodexConfig {
	model: string;
	subagentModel: string;
	baseUrl: string;
	apiKey: string;
}

/**
 * The few values the form shows, read from Codex's `config.toml`. Only the
 * provider named by `model_provider` counts. The server edits the file with a
 * real TOML parser; this is display only.
 */
export function readCodexConfig(config: unknown): CodexConfig {
	const tables = new Map<string, Map<string, string>>();
	let table = new Map<string, string>();
	tables.set("", table);
	for (const line of typeof config === "string" ? config.split(/\r?\n/) : []) {
		const header = line.match(/^\s*\[\s*([^\]]+?)\s*\]\s*(?:#.*)?$/);
		if (header) {
			table = new Map();
			tables.set(header[1].replaceAll('"', ""), table);
			continue;
		}
		const pair = line.match(/^\s*([\w-]+)\s*=\s*(["'])([^\n]*?)\2\s*(?:#.*)?$/);
		if (pair) table.set(pair[1], pair[3]);
	}

	const root = tables.get("");
	const provider = `model_providers.${root?.get("model_provider")}`;
	const authorization =
		tables.get(`${provider}.http_headers`)?.get("Authorization") ?? "";
	return {
		model: root?.get("model") ?? "",
		subagentModel: tables.get("agents")?.get("default_subagent_model") ?? "",
		baseUrl: tables.get(provider)?.get("base_url") ?? "",
		apiKey: authorization.match(/^Bearer\s+(.+)$/i)?.[1] ?? "",
	};
}
