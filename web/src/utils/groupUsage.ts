type GroupField = "rawModel" | "accountName" | "keyName" | "endpoint";
type UsageRecord = Record<string, any>;

const fallback = {
	rawModel: "Unknown model",
	accountName: "Unknown account",
	keyName: "Unknown key",
	endpoint: "Unknown endpoint",
};

const collator = new Intl.Collator(undefined, { sensitivity: "base" });

function compare(a: unknown, b: unknown) {
	if (typeof a === "number" && typeof b === "number") return a - b;
	return collator.compare(String(a ?? ""), String(b ?? ""));
}

function detail(key: string, row: UsageRecord, pending: number) {
	const promptTokens = row.promptTokens ?? 0;
	const completionTokens = row.completionTokens ?? 0;
	const cachedTokens = row.cachedTokens ?? 0;
	const totalTokens = promptTokens + completionTokens;
	const totalCost = row.cost ?? 0;
	// Only the total is billed. Estimate each component by its share of tokens.
	const rate = totalTokens ? totalCost / totalTokens : 0;
	return {
		...row,
		key,
		pending,
		promptTokens,
		completionTokens,
		cachedTokens,
		totalTokens,
		totalCost,
		requests: row.requests ?? 0,
		inputCost: Math.max(0, promptTokens - cachedTokens) * rate,
		cachedCost: cachedTokens * rate,
		outputCost: completionTokens * rate,
	};
}

const metrics = [
	"requests",
	"pending",
	"promptTokens",
	"completionTokens",
	"cachedTokens",
	"totalTokens",
	"totalCost",
	"inputCost",
	"cachedCost",
	"outputCost",
] as const;

interface UsageGroup {
	groupKey: string;
	summary: UsageRecord;
	items: UsageRecord[];
}

export function groupUsage(
	data: Record<string, UsageRecord> | undefined,
	pending: Record<string, number>,
	field: GroupField,
	sortBy: string,
	order: string,
) {
	const groups = new Map<string, UsageGroup>();
	for (const [key, row] of Object.entries(data ?? {})) {
		const account =
			field === "accountName" && row.connectionId
				? `Account ${row.connectionId.slice(0, 8)}...`
				: null;
		const groupKey = row[field] || account || fallback[field];
		let group = groups.get(groupKey);
		if (!group) {
			group = { groupKey, summary: {}, items: [] };
			groups.set(groupKey, group);
		}
		const item = detail(key, row, pending[key] ?? 0);
		group.items.push(item);
		const summary = group.summary;
		for (const metric of metrics)
			summary[metric] = (summary[metric] ?? 0) + item[metric];
		if (
			row.lastUsed &&
			(!summary.lastUsed || row.lastUsed > summary.lastUsed)
		) {
			summary.lastUsed = row.lastUsed;
		}
	}

	const direction = order === "desc" ? -1 : 1;
	for (const { items } of groups.values()) {
		if (items.length > 1)
			items.sort((a, b) => direction * compare(a[sortBy], b[sortBy]));
	}
	// Detail-only columns use the first sorted detail as the group sort key.
	const value = (g: UsageGroup) =>
		sortBy === field ? g.groupKey : (g.summary[sortBy] ?? g.items[0][sortBy]);
	return Array.from(groups.values()).sort(
		(a, b) => direction * compare(value(a), value(b)),
	);
}
