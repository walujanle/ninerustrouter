<script setup lang="ts">
import { computed, ref, watch } from "vue";
import Button from "@/components/ui/UiButton.vue";
import IconButton from "@/components/ui/UiIconButton.vue";
import type { NormalizedQuota, QuotaRow } from "./utils";
import { formatResetTime, getRemainingPercentage } from "./utils";

const PAGE_SIZE = 10;

const props = withDefaults(
	defineProps<{
		quotas?: QuotaRow[];
		compact?: boolean;
		sortMode?: string;
		showSortLabel?: boolean;
		onHideQuota?: ((quota: NormalizedQuota) => void) | null;
	}>(),
	{
		quotas: () => [],
		compact: false,
		sortMode: "default",
		showSortLabel: false,
		onHideQuota: null,
	},
);

/**
 * Format reset time display (Today, 12:00 PM)
 */
function formatResetTimeDisplay(resetTime: string | null | undefined) {
	if (!resetTime) return null;

	try {
		const date = new Date(resetTime);
		const now = new Date();
		const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
		const tomorrow = new Date(today);
		tomorrow.setDate(tomorrow.getDate() + 1);

		let dayStr = "";
		if (date >= today && date < tomorrow) {
			dayStr = "Today";
		} else if (
			date >= tomorrow &&
			date < new Date(tomorrow.getTime() + 24 * 60 * 60 * 1000)
		) {
			dayStr = "Tomorrow";
		} else {
			dayStr = date.toLocaleDateString("en-US", {
				month: "short",
				day: "numeric",
			});
		}

		const timeStr = date.toLocaleTimeString("en-US", {
			hour: "numeric",
			minute: "2-digit",
			hour12: true,
		});

		return `${dayStr}, ${timeStr}`;
	} catch {
		return null;
	}
}

/**
 * Get color classes based on remaining percentage
 */
function getColorClasses(remainingPercentage: number) {
	if (remainingPercentage > 70) {
		return {
			text: "text-success",
			bg: "bg-green-500",
			bgLight: "bg-green-500/10",
			icon: "check_circle",
			status: "Healthy",
		};
	}

	if (remainingPercentage >= 30) {
		return {
			text: "text-warning",
			bg: "bg-yellow-500",
			bgLight: "bg-yellow-500/10",
			icon: "warning",
			status: "Low",
		};
	}

	return {
		text: "text-danger",
		bg: "bg-red-500",
		bgLight: "bg-red-500/10",
		icon: "error",
		status: "Critical",
	};
}

function usageText(quota: NormalizedQuota) {
	const total = quota.total > 0 ? quota.total.toLocaleString() : "∞";
	const text = `${quota.used.toLocaleString()} / ${total}`;
	return quota.unit ? `${text} ${quota.unit}` : text;
}

function sortQuotas(quotas: NormalizedQuota[], sortMode: string) {
	if (sortMode === "remaining-asc") {
		return [...quotas].sort(
			(a, b) => a.remaining - b.remaining || a.name.localeCompare(b.name),
		);
	}

	if (sortMode === "remaining-desc") {
		return [...quotas].sort(
			(a, b) => b.remaining - a.remaining || a.name.localeCompare(b.name),
		);
	}

	return quotas;
}

const page = ref(1);

const normalizedQuotas = computed<NormalizedQuota[]>(() =>
	props.quotas.map((quota, index) => ({
		...quota,
		index,
		remaining: getRemainingPercentage(quota),
	})),
);

const sortedQuotas = computed(() =>
	sortQuotas(normalizedQuotas.value, props.sortMode),
);

const totalPages = computed(() =>
	Math.max(1, Math.ceil(sortedQuotas.value.length / PAGE_SIZE)),
);

watch([() => props.sortMode, () => props.quotas], () => {
	page.value = 1;
});

watch(totalPages, (value) => {
	page.value = Math.min(page.value, value);
});

const currentPageRows = computed(() =>
	sortedQuotas.value.slice((page.value - 1) * PAGE_SIZE, page.value * PAGE_SIZE),
);
const pageStart = computed(() =>
	sortedQuotas.value.length === 0 ? 0 : (page.value - 1) * PAGE_SIZE + 1,
);
const pageEnd = computed(() =>
	Math.min(page.value * PAGE_SIZE, sortedQuotas.value.length),
);

const cellPad = computed(() => (props.compact ? "py-3" : "py-3 px-3"));
const nameText = computed(() => (props.compact ? "text-xs" : "text-sm"));
const resetPrimary = computed(() => (props.compact ? "text-xs" : "text-sm"));
const resetSecondary = computed(() =>
	props.compact ? "text-xs leading-tight" : "text-xs",
);
const sortLabel = "Sorted by account remaining";
const hasHideAction = computed(() => typeof props.onHideQuota === "function");
</script>

<template>
  <div v-if="quotas && quotas.length > 0" class="space-y-2">
    <div class="flex items-center justify-between gap-2">
      <div class="text-xs text-text-muted">
        {{ sortedQuotas.length }} quota{{ sortedQuotas.length > 1 ? "s" : "" }}
      </div>
      <div
        v-if="props.showSortLabel"
        class="rounded-md border border-border bg-surface-2 px-2 py-1 text-xs text-text-muted"
      >
        {{ sortLabel }}
      </div>
    </div>

    <div class="space-y-px">
      <div
        v-for="quota in currentPageRows"
        :key="`${quota.name}-${quota.index}`"
        :class="`flex items-center gap-3 border-b border-border-subtle last:border-b-0 ${cellPad}`"
      >
        <!-- Name -->
        <div class="flex w-1/3 max-w-36 min-w-0 items-center gap-1.5">
          <AppIcon
            :name="getColorClasses(quota.remaining).icon"
            class="text-[13px] shrink-0"
            :class="getColorClasses(quota.remaining).text"
            :title="getColorClasses(quota.remaining).status"
            aria-hidden="true"
          />
          <span class="sr-only">{{ getColorClasses(quota.remaining).status }}</span>
          <span :class="`${nameText} font-medium text-text-main truncate`">
            {{ quota.name }}
          </span>
        </div>

        <!-- Progress + used/total -->
        <div :class="`min-w-0 flex-1 space-y-1.5`">
          <div
            v-if="quota.unlimited !== true && quota.isCreditBalance !== true"
            :class="`h-1.5 rounded-full overflow-hidden border ${getColorClasses(quota.remaining).bgLight} ${
              quota.remaining === 0 ? 'border-border' : 'border-transparent'
            }`"
          >
            <div
              :class="`h-full transition-all duration-300 ${getColorClasses(quota.remaining).bg}`"
              :style="{ width: `${Math.min(quota.remaining, 100)}%` }"
            />
          </div>

          <div
            :class="`flex items-center justify-between gap-1 min-w-0 text-xs`"
          >
            <span
              class="text-text-muted truncate"
              :title="
                quota.unlimited === true
                  ? `${quota.used.toLocaleString()} used · Unlimited`
                  : quota.isCreditBalance === true
                    ? `Credit balance: ${quota.total.toFixed(2)} ${quota.currency || ''}`
                    : usageText(quota)
              "
            >
              {{
                quota.unlimited === true
                  ? `${quota.used.toLocaleString()} used · Unlimited`
                  : quota.isCreditBalance === true
                    ? `Credit: ${quota.total.toFixed(2)} ${quota.currency || ''}`
                    : usageText(quota)
              }}
            </span>
            <span
              :class="`font-medium ${quota.unlimited === true ? 'text-success' : quota.isCreditBalance === true ? 'text-blue-600 dark:text-blue-400' : getColorClasses(quota.remaining).text} shrink-0`"
            >
              {{
                quota.unlimited === true
                  ? "Unlimited"
                  : quota.isCreditBalance === true
                    ? ""
                    : `${quota.remaining}%`
              }}
            </span>
          </div>
        </div>

        <!-- Reset time -->
        <div class="min-w-0 shrink sm:w-28 sm:shrink-0 sm:text-right">
          <template v-if="formatResetTime(quota.resetAt) !== '-' || formatResetTimeDisplay(quota.resetAt)">
            <template v-if="props.compact">
              <div
                :class="`${resetPrimary} text-text-main font-medium truncate`"
                :title="formatResetTimeDisplay(quota.resetAt) || ''"
              >
                {{
                  formatResetTime(quota.resetAt) !== "-"
                    ? quota.recurring !== false
                      ? `in ${formatResetTime(quota.resetAt)}`
                      : `expires in ${formatResetTime(quota.resetAt)}`
                    : formatResetTimeDisplay(quota.resetAt)
                }}
              </div>
            </template>
            <template v-else>
              <div class="min-w-0 space-y-0.5">
                <div
                  v-if="formatResetTime(quota.resetAt) !== '-'"
                  :class="`${resetPrimary} text-text-main font-medium truncate`"
                >
                  {{
                    quota.recurring !== false
                      ? `in ${formatResetTime(quota.resetAt)}`
                      : `expires in ${formatResetTime(quota.resetAt)}`
                  }}
                </div>
                <div
                  v-if="formatResetTimeDisplay(quota.resetAt)"
                  :class="`${resetSecondary} text-text-muted truncate`"
                >
                  {{ formatResetTimeDisplay(quota.resetAt) }}
                </div>
              </div>
            </template>
          </template>
          <div v-else :class="`${resetPrimary} text-text-muted italic`">N/A</div>
        </div>

        <!-- Hide action -->
        <IconButton
          v-if="hasHideAction"
          icon="visibility_off"
          size="sm"
          :label="`Hide quota ${quota.name}`"
          @click="props.onHideQuota?.(quota)"
        />
      </div>
    </div>

    <div v-if="totalPages > 1" class="flex flex-wrap items-center justify-between gap-3 pt-2 text-xs text-text-muted">
      <span>Showing {{ pageStart }}-{{ pageEnd }} of {{ sortedQuotas.length }}</span>
      <div class="flex items-center gap-2">
        <Button variant="outline" size="sm" :disabled="page === 1" @click="page = Math.max(1, page - 1)">Prev</Button>
        <span class="tabular-nums">Page {{ page }} / {{ totalPages }}</span>
        <Button variant="outline" size="sm" :disabled="page === totalPages" @click="page = Math.min(totalPages, page + 1)">Next</Button>
      </div>
    </div>
  </div>
</template>
