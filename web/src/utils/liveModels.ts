import type { ModelCaps } from "@/hooks/useModelCaps";

/**
 * Capabilities off a row of a provider's own list. `/api/models` only covers
 * the shipped catalog, so a model the provider added since has just these.
 */
export function liveModelCaps(
	row: Record<string, any> | null | undefined,
): ModelCaps | null {
	if (typeof row?.isVL !== "boolean" && typeof row?.isReasoning !== "boolean")
		return null;
	return {
		vision: row.isVL === true,
		search: false,
		reasoning: row.isReasoning === true,
		contextWindow: row.contextLength,
		maxOutput: row.maxOutputTokens,
		thinkingLevels: row.thinking_levels,
	};
}
