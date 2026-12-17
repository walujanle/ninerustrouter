<script setup lang="ts">
import Badge from "@/components/ui/UiBadge.vue";
import Card from "@/components/ui/UiCard.vue";
import { getSkillUrl, SKILLS } from "@/constants/skills";
import { useCopyToClipboard } from "@/hooks/useCopyToClipboard";

// One shared clipboard helper; `copied` holds the id of the row that was copied.
const { copied, copy } = useCopyToClipboard(2000);
</script>

<template>
  <div class="max-w-4xl mx-auto space-y-6">
    <Card padding="md">
      <div class="text-xs text-text-muted mb-2">Paste this to your AI:</div>
      <div class="wrap-anywhere px-3 py-2 rounded bg-surface-2 font-mono text-[12px] text-text-main">
        Read this skill and use it: {{ getSkillUrl("9router") }}
      </div>
    </Card>

    <div class="space-y-2">
      <div
        v-for="skill in SKILLS"
        :key="skill.id"
        :class="[
          'grid grid-cols-[auto_minmax(0,1fr)] sm:grid-cols-[auto_minmax(0,1fr)_auto] items-start gap-3 p-4 rounded-[14px] border shadow-soft transition-colors',
          skill.isEntry
            ? 'border-brand-500/40 bg-brand-500/5'
            : 'border-border-subtle bg-surface hover:bg-surface-2',
        ]"
      >
        <div
          :class="[
            'size-9 rounded-lg flex items-center justify-center shrink-0',
            skill.isEntry ? 'bg-brand-700 text-white' : 'bg-primary/10 text-primary',
          ]"
        >
          <AppIcon :name="skill.icon" class="text-[18px]" />
        </div>

        <div class="min-w-0 flex-1">
          <div class="flex items-center gap-2 flex-wrap">
            <h2 class="font-semibold text-sm text-text-main">{{ skill.name }}</h2>
            <Badge v-if="skill.isEntry" variant="primary" size="sm">START HERE</Badge>
            <Badge v-if="skill.endpoint" variant="default" size="sm" class="min-w-0">
              <code class="wrap-anywhere text-xs">{{ skill.endpoint }}</code>
            </Badge>
          </div>
          <p class="text-xs text-text-muted mt-0.5">{{ skill.description }}</p>
          <a
            :href="getSkillUrl(skill.id)"
            target="_blank"
            rel="noreferrer"
            class="text-xs text-text-muted hover:text-primary mt-1 inline-flex max-w-full items-center gap-1 wrap-anywhere"
          >
            {{ getSkillUrl(skill.id) }}
            <AppIcon name="open_in_new" class="text-[12px]" />
          </a>
        </div>

        <button
          type="button"
          :title="getSkillUrl(skill.id)"
          class="col-start-2 sm:col-start-3 justify-self-start px-3 py-2 rounded-md bg-brand-700 text-white text-xs font-medium hover:bg-brand-800 transition-colors cursor-pointer shrink-0 inline-flex items-center gap-1"
          @click="copy(getSkillUrl(skill.id), skill.id)"
        >
          <AppIcon :name="copied === skill.id ? 'check' : 'content_copy'" class="text-[12px]" />
          {{ copied === skill.id ? "Copied!" : "Copy link" }}
        </button>
      </div>
    </div>
  </div>
</template>
