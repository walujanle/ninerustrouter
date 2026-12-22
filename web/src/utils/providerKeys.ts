import { post } from "@/utils/api";

/** Ask the provider whether it accepts a key. An unreachable provider counts as no. */
export async function isProviderKeyValid(
	provider: string,
	apiKey: string,
	providerSpecificData?: Record<string, any>,
): Promise<boolean> {
	try {
		const result = (await post("/api/providers/validate", {
			provider,
			apiKey,
			providerSpecificData,
		})) as { valid?: boolean };
		return result.valid === true;
	} catch {
		return false;
	}
}
