<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useRoute } from "vue-router";

const route = useRoute();
const status = ref<"processing" | "success" | "done" | "failed" | "manual">("processing");
const currentUrl = ref("");
const failure = ref("");

onMounted(() => {
	currentUrl.value = window.location.href;
	const q = route.query;
	const code = (q.code as string) ?? null;
	const token = (q.token as string) ?? null;
	const state = (q.state as string) ?? null;
	const error = (q.error as string) ?? null;
	const errorDescription = (q.error_description as string) ?? null;

	const callbackData = { code, token, state, error, errorDescription, fullUrl: window.location.href };

	// Only the dashboard opener (same origin) or the Codex helper on its fixed
	// loopback port may receive the code/state. Any other origin is hostile.
	const expectedOrigins = [window.location.origin, "http://localhost:1455"];

	if (window.opener) {
		for (const origin of expectedOrigins) {
			try {
				window.opener.postMessage({ type: "oauth_callback", data: callbackData }, origin);
			} catch {
				// The other channels below still deliver the result.
			}
		}
	}

	try {
		const channel = new BroadcastChannel("oauth_callback");
		channel.postMessage(callbackData);
		channel.close();
	} catch {
		// Not every browser has it; localStorage is the last channel.
	}

	try {
		localStorage.setItem("oauth_callback", JSON.stringify({ ...callbackData, timestamp: Date.now() }));
	} catch {
		// Storage is blocked: the user can still paste the URL by hand.
	}

	if (!(code || token || error)) {
		status.value = "manual";
		return;
	}
	if (error) {
		failure.value = errorDescription || error;
		status.value = "failed";
		return;
	}

	status.value = "success";
	setTimeout(() => {
		window.close();
		setTimeout(() => {
			status.value = "done";
		}, 500);
	}, 1500);
});
</script>

<template>
  <main class="min-h-dvh flex items-center justify-center bg-bg">
    <div class="text-center p-8 max-w-md">
      <template v-if="status === 'processing'">
        <div class="size-16 mx-auto mb-4 rounded-full bg-primary/10 flex items-center justify-center">
          <AppIcon name="progress_activity" class="text-3xl text-primary animate-spin" />
        </div>
        <h1 class="text-xl font-semibold mb-2">Signing in…</h1>
        <p class="text-text-muted">This takes a moment.</p>
      </template>

      <template v-else-if="status === 'success' || status === 'done'">
        <div class="size-16 mx-auto mb-4 rounded-full bg-green-100 dark:bg-green-900/30 flex items-center justify-center">
          <AppIcon name="check_circle" class="text-3xl text-green-600" />
        </div>
        <h1 class="text-xl font-semibold mb-2">Account connected</h1>
        <p class="text-text-muted">
          {{ status === "success" ? "This window closes by itself." : "You can close this tab." }}
        </p>
      </template>

      <template v-else-if="status === 'failed'">
        <div class="size-16 mx-auto mb-4 rounded-full bg-red-500/10 flex items-center justify-center">
          <AppIcon name="error" class="text-3xl text-danger" />
        </div>
        <h1 class="text-xl font-semibold mb-2">The account was not connected</h1>
        <p role="alert" class="text-text-muted wrap-anywhere">{{ failure }}</p>
        <p class="mt-2 text-text-muted">Close this tab and try again from the dashboard.</p>
      </template>

      <template v-else>
        <div class="size-16 mx-auto mb-4 rounded-full bg-yellow-100 dark:bg-yellow-900/30 flex items-center justify-center">
          <AppIcon name="info" class="text-3xl text-yellow-600" />
        </div>
        <h1 class="text-xl font-semibold mb-2">Copy this URL</h1>
        <p class="text-text-muted mb-4">Copy the address below and paste it into the dashboard.</p>
        <div class="bg-surface border border-border rounded-lg p-3 text-left">
          <code class="text-xs break-all">{{ currentUrl }}</code>
        </div>
      </template>
    </div>
  </main>
</template>
