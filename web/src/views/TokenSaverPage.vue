<script setup lang="ts">
import { computed, onMounted } from "vue";

import SegmentedControl from "@/components/ui/SegmentedControl.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import Toggle from "@/components/ui/UiToggle.vue";
import { useSettingsStore } from "@/stores/settings";

interface Level {
	value: string;
	label: string;
	effect: string;
}

interface StyleSaver {
	title: string;
	name: string;
	url: string;
	description: string;
	enabledField: string;
	levelField: string;
	levels: Level[];
}

/** Savers that add a style instruction to the system prompt. */
const STYLE_SAVERS: StyleSaver[] = [
	{
		title: "Shorter answers",
		name: "Caveman",
		url: "https://github.com/JuliusBrussee/caveman",
		description: "Asks the model to answer in fewer words.",
		enabledField: "cavemanEnabled",
		levelField: "cavemanLevel",
		levels: [
			{ value: "lite", label: "Lite", effect: "Drops filler and keeps full sentences." },
			{ value: "full", label: "Full", effect: "Drops articles and allows fragments." },
			{ value: "ultra", label: "Ultra", effect: "Writes in telegram style." },
		],
	},
	{
		title: "Less code",
		name: "Ponytail",
		url: "https://github.com/DietrichGebert/ponytail",
		description: "Asks the model for the smallest change that works.",
		enabledField: "ponytailEnabled",
		levelField: "ponytailLevel",
		levels: [
			{ value: "lite", label: "Lite", effect: "Builds what you ask and mentions a simpler option." },
			{ value: "full", label: "Full", effect: "Tries the standard library and native features first." },
			{ value: "ultra", label: "Ultra", effect: "Prefers deleting code to adding it." },
		],
	},
];

const settingsStore = useSettingsStore();
const settings = computed<Record<string, any>>(() => settingsStore.settings ?? {});

/** The server treats a level it does not know as `full`. */
function level(saver: StyleSaver): Level {
	const stored = settings.value[saver.levelField];
	return saver.levels.find((option) => option.value === stored) ?? saver.levels[1];
}

async function savePrompt(event: Event) {
	const customPrompt = (event.target as HTMLTextAreaElement).value;
	if (customPrompt !== (settings.value.customPrompt || "")) {
		await settingsStore.patchSettings({ customPrompt });
	}
}

onMounted(() => settingsStore.fetchSettings({ force: true }));
</script>

<template>
  <Card>
    <div v-if="settingsStore.error && !settingsStore.settings" role="alert" class="flex flex-wrap items-center justify-between gap-3 text-sm text-danger">
      Could not load settings.
      <Button variant="outline" @click="settingsStore.fetchSettings()">Retry</Button>
    </div>
    <div v-else class="divide-y divide-border">
      <div class="flex items-center justify-between gap-6 pb-6">
        <div class="min-w-0">
          <h2 class="font-medium">
            Shorter tool output
            <a href="https://github.com/rtk-ai/rtk" target="_blank" rel="noreferrer" class="ml-1 text-xs font-normal text-primary underline">RTK</a>
          </h2>
          <p class="mt-1 text-sm text-text-muted">Compresses git, grep, ls, tree and log output before it reaches the model.</p>
        </div>
        <Toggle
          aria-label="Shorter tool output"
          :disabled="!settingsStore.settings"
          :model-value="settings.rtkEnabled !== false"
          @update:model-value="settingsStore.patchSettings({ rtkEnabled: $event })"
        />
      </div>

      <div v-for="saver in STYLE_SAVERS" :key="saver.name" class="py-6">
        <div class="flex items-center justify-between gap-6">
          <div class="min-w-0">
            <h2 class="font-medium">
              {{ saver.title }}
              <a :href="saver.url" target="_blank" rel="noreferrer" class="ml-1 text-xs font-normal text-primary underline">{{ saver.name }}</a>
            </h2>
            <p class="mt-1 text-sm text-text-muted">{{ saver.description }}</p>
          </div>
          <Toggle
            :aria-label="saver.title"
            :disabled="!settingsStore.settings"
            :model-value="settings[saver.enabledField] === true"
            @update:model-value="settingsStore.patchSettings({ [saver.enabledField]: $event })"
          />
        </div>
        <div v-if="settings[saver.enabledField] === true" class="mt-4 flex flex-wrap items-center gap-x-4 gap-y-2">
          <SegmentedControl
            size="sm"
            :aria-label="`${saver.title} level`"
            :options="saver.levels"
            :model-value="level(saver).value"
            @update:model-value="settingsStore.patchSettings({ [saver.levelField]: $event })"
          />
          <p class="text-sm text-text-muted">{{ level(saver).effect }}</p>
        </div>
      </div>

      <div class="pt-6">
        <div class="flex items-center justify-between gap-6">
          <div class="min-w-0">
            <h2 class="font-medium">Custom system prompt</h2>
            <p class="mt-1 text-sm text-text-muted">Adds your own instruction to every request.</p>
          </div>
          <Toggle
            aria-label="Custom system prompt"
            :disabled="!settingsStore.settings"
            :model-value="settings.customPromptEnabled === true"
            @update:model-value="settingsStore.patchSettings({ customPromptEnabled: $event })"
          />
        </div>
        <div v-if="settings.customPromptEnabled === true" class="mt-4">
          <!-- Saved on change, which fires when the field loses focus. -->
          <textarea
            aria-label="Custom system prompt text"
            aria-describedby="custom-prompt-help"
            :value="settings.customPrompt || ''"
            rows="4"
            placeholder="Edit existing files instead of creating new ones."
            class="w-full rounded-lg border border-border bg-surface-2 p-3 text-sm text-text-main focus:border-primary/50 focus:outline-none focus:ring-1 focus:ring-primary/30"
            @change="savePrompt"
          />
          <p id="custom-prompt-help" class="mt-2 text-xs text-text-muted">
            Saved when you leave the field. Applies to every provider and model. An empty prompt adds nothing.
          </p>
        </div>
      </div>
    </div>
  </Card>
</template>
