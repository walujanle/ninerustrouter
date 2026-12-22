const CONTEXT_MARKER = /(?:\[1m\])+$/i;

/**
 * Claude Code reads a trailing `[1m]` as "this model has a 1M context". It is
 * not part of the model id, so it is removed before it is added.
 */
export function setContextMarker(model: string, enabled: boolean): string {
	const id = model.trim().replace(CONTEXT_MARKER, "");
	return id && enabled ? `${id}[1m]` : id;
}
