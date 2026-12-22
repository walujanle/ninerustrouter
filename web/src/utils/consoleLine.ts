/** One captured log line and the level it was logged at. */
export interface ConsoleEntry {
	line: string;
	level: string;
}

// "[12:34:56] " | symbols before the tag | "[CONTEXT]" | message
const LINE_RE =
	/^(\[\d{1,2}:\d{2}:\d{2}\]\s*)?(?:([^\w[\]]*)(\[[A-Za-z][^\]\n]*\]))?([\s\S]*)$/;

/** Split a line so its timestamp and tag can be coloured apart. */
export function splitConsoleLine(line: string) {
	const [, time = "", symbol = "", context = "", message = ""] =
		line.match(LINE_RE) ?? [];
	return { time, symbol, context, message };
}
