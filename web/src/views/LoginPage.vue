<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import Input from "@/components/ui/UiInput.vue";
import { usePageVisible } from "@/hooks/usePageVisible";
import { get } from "@/utils/api";

const password = ref("");
const error = ref("");
const resetHint = ref("");
const retryAfter = ref(0);
const loading = ref(false);
const hasPassword = ref<boolean | null>(null);
const mustChange = ref(false);
const newPassword = ref("");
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
			window.location.assign("/dashboard");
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

async function handleLogin(e: Event) {
	e.preventDefault();
	if (loading.value || retryAfter.value > 0) return;
	loading.value = true;
	error.value = "";
	resetHint.value = "";
	try {
		const res = await fetch("/api/auth/login", {
			method: "POST",
			signal,
			headers: { "Content-Type": "application/json" },
			body: JSON.stringify({ password: password.value }),
		});
		if (res.ok) {
			const data = await res.json();
			if (data.mustChangePassword) {
				mustChange.value = true;
				return;
			}
			window.location.assign("/dashboard");
		} else {
			const data = await res.json();
			error.value = data.error || "Invalid password";
			if (data.resetHint) resetHint.value = data.resetHint;
			const delay = Number(data.retryAfter);
			if (Number.isFinite(delay) && delay > 0) {
				retryAt.value = Date.now() + delay * 1000;
			}
		}
	} catch {
		error.value = "An error occurred. Please try again.";
	} finally {
		loading.value = false;
	}
}

async function handleSetNewPassword(e: Event) {
	e.preventDefault();
	if (loading.value || retryAfter.value > 0) return;
	loading.value = true;
	error.value = "";
	try {
		const res = await fetch("/api/settings", {
			method: "PATCH",
			signal,
			headers: { "Content-Type": "application/json" },
			body: JSON.stringify({ currentPassword: password.value, newPassword: newPassword.value }),
		});
		if (res.ok) {
			window.location.assign("/dashboard");
		} else {
			const data = await res.json();
			error.value = data.error || "Failed to set password";
		}
	} catch {
		error.value = "An error occurred. Please try again.";
	} finally {
		loading.value = false;
	}
}
</script>

<template>
  <div v-if="hasPassword === null" class="min-h-screen flex items-center justify-center bg-bg p-4">
    <div class="text-center">
      <div class="inline-block animate-spin rounded-full h-8 w-8 border-b-2 border-primary" />
      <p class="text-text-muted mt-4">Loading...</p>
    </div>
  </div>

  <main v-else class="min-h-dvh flex items-center justify-center bg-bg p-4">
    <div class="relative z-10 w-full max-w-md">
      <div class="text-center mb-8">
        <h1 class="text-2xl font-semibold tracking-tight mb-2">NineRustRouter</h1>
        <p class="text-text-muted">Enter your password to access the dashboard</p>
      </div>

      <Card>
        <form v-if="mustChange" class="flex flex-col gap-4" @submit="handleSetNewPassword">
          <p class="text-sm text-amber-800 dark:text-amber-400 text-center">
            Set a new password before accessing the dashboard remotely.
          </p>
          <div class="flex flex-col gap-2">
            <Input v-model="newPassword" label="New password" type="password" autocomplete="new-password" :error="error" required />
          </div>
          <Button type="submit" variant="primary" full-width :loading="loading" :disabled="!newPassword">Set password</Button>
        </form>

        <div v-else class="flex flex-col gap-4">
          <form class="flex flex-col gap-4" @submit="handleLogin">
            <div class="flex flex-col gap-2">
              <Input v-model="password" label="Password" type="password" autocomplete="current-password" :error="error" required />
              <p v-if="retryAfter > 0" class="text-xs text-amber-800 dark:text-amber-400">
                Locked. Retry in <span class="font-mono">{{ retryAfter }}s</span>.
              </p>
              <p v-if="resetHint" class="text-xs text-text-muted">
                Forgot password? Open <code class="bg-sidebar px-1 rounded">9router</code> CLI on the host → <b>Settings</b> → <b>Reset Password to Default</b>.
              </p>
            </div>

            <Button type="submit" variant="primary" full-width :loading="loading" :disabled="retryAfter > 0">
              {{ retryAfter > 0 ? `Wait ${retryAfter}s` : "Login" }}
            </Button>

            <p class="text-xs text-center text-text-muted mt-2">
              Default password is <code class="bg-sidebar px-1 rounded">123456</code>
            </p>
            <p v-if="hasPassword === false" class="text-xs text-center text-amber-800 dark:text-amber-400">
              Security risk: no password set. You will be asked to set one when logging in remotely.
            </p>
          </form>
        </div>
      </Card>
    </div>
  </main>
</template>
