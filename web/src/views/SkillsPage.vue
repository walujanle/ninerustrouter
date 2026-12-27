<script setup lang="ts">
import Badge from "@/components/ui/UiBadge.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import { getSkillUrl, SKILLS } from "@/constants/skills";
import { useCopyToClipboard } from "@/hooks/useCopyToClipboard";

// One shared clipboard helper; `copied` holds the id of the row that was copied.
const { copied, copy } = useCopyToClipboard(2000);
</script>

<template>
  <div class="mx-auto flex max-w-4xl flex-col gap-6">
    <Card padding="md">
      <h2 class="mb-3 text-sm font-medium">Paste this to your AI</h2>
      <div class="wrap-anywhere rounded-lg bg-surface-2 px-4 py-3 font-mono text-xs leading-relaxed text-text-main">
        Read this skill and use it: {{ getSkillUrl("9router") }}
      </div>
    </Card>

    <div class="flex flex-col gap-4">
      <div
        v-for="skill in SKILLS"
        :key="skill.id"
        :class="[
          'grid grid-cols-[auto_minmax(0,1fr)] sm:grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-4 gap-y-3 rounded-xl border p-4 shadow-soft sm:px-6 sm:py-5',
          skill.isEntry
            ? 'border-brand-500/40 bg-brand-500/5'
            : 'border-border bg-surface',
        ]"
      >
        <div
          :class="[
            'size-9 rounded-lg flex items-center justify-center shrink-0 self-start',
            skill.isEntry ? 'bg-brand-700 text-white' : 'bg-surface-2 text-text-muted',
          ]"
        >
          <AppIcon :name="skill.icon" class="text-[18px]" />
        </div>

        <div class="min-w-0 flex-1">
          <div class="flex items-center gap-2 flex-wrap">
            <h2 class="font-semibold text-sm text-text-main">{{ skill.name }}</h2>
            <Badge v-if="skill.isEntry" variant="primary" size="sm">Start here</Badge>
            <Badge v-if="skill.endpoint" variant="default" size="sm" class="min-w-0">
              <code class="wrap-anywhere text-xs">{{ skill.endpoint }}</code>
            </Badge>
          </div>
          <p class="mt-1.5 text-sm text-text-muted">{{ skill.description }}</p>
          <a
            :href="getSkillUrl(skill.id)"
            target="_blank"
            rel="noreferrer"
            class="text-xs text-text-muted hover:text-primary mt-1.5 inline-flex max-w-full items-center gap-1.5 wrap-anywhere"
          >
            {{ getSkillUrl(skill.id) }}
            <AppIcon name="open_in_new" class="text-[12px]" />
          </a>
        </div>

        <Button
          class="col-start-2 justify-self-start sm:col-start-3"
          size="sm"
          :variant="skill.isEntry ? 'primary' : 'outline'"
          :icon="copied === skill.id ? 'check' : 'content_copy'"
          :title="getSkillUrl(skill.id)"
          @click="copy(getSkillUrl(skill.id), skill.id)"
        >
          {{ copied === skill.id ? "Copied" : "Copy link" }}
        </Button>
      </div>
    </div>
  </div>
</template>
