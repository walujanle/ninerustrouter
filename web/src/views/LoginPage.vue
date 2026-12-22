<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute } from "vue-router";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import Input from "@/components/ui/UiInput.vue";
import { usePageVisible } from "@/hooks/usePageVisible";
import { get, post } from "@/utils/api";
import { dashboardRedirect } from "@/utils/redirect";

const target = dashboardRedirect(useRoute().query.redirect);
const password = ref("");
const error = ref("");
const retryAfter = ref(0);
const loading = ref(false);
const hasPassword = ref<boolean | null>(null);
const lifetime = new AbortController();
const { signal } = lifetime;
const visible = usePageVisible();
const retryAt = ref(0);

onMounted(async () => {
	try {
		const status = await get("/api/auth/status", { signal, timeoutMs: 5000, cache: "no-store" }) as {
			authenticated: boolean;
			requireLogin: boolean;
			hasPassword: boolean;
		};
		if (signal.aborted) return;
		if (status.authenticated === true || status.requireLogin === false) {
			window.location.assign(target);
			return;
		}
		hasPassword.value = !!status.hasPassword;
	} catch {
		if (!signal.aborted) hasPassword.value = true;
	}
});

onBeforeUnmount(() => lifetime.abort());

watch([retryAt, visible], ([deadline, shown], _, onCleanup) => {
	if (!shown || !deadline) return;
	let timer: ReturnType<typeof setTimeout>;
	function tick() {
		const remaining = deadline - Date.now();
		retryAfter.value = Math.max(0, Math.ceil(remaining / 1000));
		if (remaining > 0) timer = setTimeout(tick, Math.min(1000, remaining));
	}
	tick();
	onCleanup(() => clearTimeout(timer));
});

async function handleLogin() {
	if (loading.value || retryAfter.value > 0) return;
	loading.value = true;
	error.value = "";
	try {
		const result = await post("/api/auth/login", { password: password.value }, { signal }) as { success?: boolean } | null;
		if (signal.aborted) return;
		if (result?.success) window.location.assign(target);
		else error.value = "The server sent an unexpected answer. Try again.";
	} catch (cause) {
		if (signal.aborted) return;
		const failure = cause as { data?: { error?: string; retryAfter?: number } };
		error.value = failure.data?.error || "Could not reach the server. Try again.";
		const delay = Number(failure.data?.retryAfter);
		if (Number.isFinite(delay) && delay > 0) retryAt.value = Date.now() + delay * 1000;
	} finally {
		loading.value = false;
	}
}
</script>

<template>
  <div v-if="hasPassword === null" class="min-h-screen flex items-center justify-center bg-bg p-4">
    <div class="text-center">
      <div class="inline-block animate-spin rounded-full h-8 w-8 border-b-2 border-primary" />
      <p role="status" class="text-text-muted mt-4">Checking your session…</p>
    </div>
  </div>

  <main v-else class="min-h-dvh flex items-center justify-center bg-bg p-4">
    <div class="relative z-10 w-full max-w-md">
      <div class="text-center mb-8">
        <h1 class="text-2xl font-semibold tracking-tight mb-2">NineRustRouter</h1>
        <p class="text-text-muted">Sign in to the dashboard</p>
      </div>

      <Card>
        <form class="flex flex-col gap-4" @submit.prevent="handleLogin">
          <Input v-model="password" label="Password" type="password" autocomplete="current-password" :error="error" required />
          <Button type="submit" variant="primary" full-width :loading="loading" :disabled="retryAfter > 0">
            {{ retryAfter > 0 ? `Try again in ${retryAfter}s` : "Sign in" }}
          </Button>
          <p v-if="hasPassword === false" class="text-sm text-text-muted">
            On the host computer, sign in with <code>123456</code> and set your own password in Settings.
            Remote access needs your own password.
          </p>
        </form>
      </Card>
    </div>
  </main>
</template>
