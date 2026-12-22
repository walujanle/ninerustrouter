import { useNotificationStore } from "@/stores/notification";

/**
 * Run a change and report whether it worked. A failure shows `failure` followed
 * by the server's reason, so no control can fail silently.
 */
export async function attempt(
	failure: string,
	action: () => Promise<unknown>,
): Promise<boolean> {
	try {
		await action();
		return true;
	} catch (error) {
		if ((error as Error)?.name === "AbortError") return false;
		const reason = (error as Error)?.message;
		useNotificationStore().error(reason ? `${failure} ${reason}` : failure);
		return false;
	}
}
