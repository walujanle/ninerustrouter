export interface CliTool {
	id: "claude" | "codex" | "hermes";
	name: string;
	image: string;
	description: string;
}

/** The CLI tools whose config file the server can write. */
export const CLI_TOOLS: CliTool[] = [
	{
		id: "claude",
		name: "Claude Code",
		image: "/providers/claude.png",
		description: "Anthropic's coding agent",
	},
	{
		id: "codex",
		name: "Codex",
		image: "/providers/codex.png",
		description: "OpenAI's coding agent, CLI and app",
	},
	{
		id: "hermes",
		name: "Hermes Agent",
		image: "/providers/hermes.png",
		description: "The agent from Nous Research",
	},
];
