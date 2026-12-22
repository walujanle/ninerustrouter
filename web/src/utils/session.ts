import { useNotificationStore } from "@/stores/notification";
import { post } from "@/utils/api";
import { attempt } from "@/utils/attempt";
import { confirmAction } from "@/utils/confirm";

export async function logOut(): Promise<void> {
	const done = await attempt("Could not log out.", () =>
		post("/api/auth/logout", {}),
	);
	if (done) window.location.assign("/login");
}

export async function stopServer(): Promise<void> {
	const confirmed = await confirmAction({
		title: "Stop the server",
		message:
			"Stop NineRustRouter? Clients cannot connect until you start it again.",
		confirmText: "Stop",
	});
	if (!confirmed) return;
	const notify = useNotificationStore();
	try {
		await post("/api/version/shutdown", {});
	} catch (error) {
		// No status means the connection dropped, which is the server exiting.
		if ((error as { status?: number }).status) {
			notify.error(`Could not stop the server. ${(error as Error).message}`);
			return;
		}
	}
	notify.addNotification({
		type: "info",
		message: "The server has stopped. Start it again to use the dashboard.",
		duration: 0,
	});
}
