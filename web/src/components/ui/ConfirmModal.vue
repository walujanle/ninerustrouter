<script setup lang="ts">
import { pendingQuestion } from "@/utils/confirm";
import Button from "./UiButton.vue";
import Modal from "./UiModal.vue";
</script>

<template>
  <!-- v-if, so the dialog mounts last and sits above any modal already open. -->
  <Modal v-if="pendingQuestion" is-open :title="pendingQuestion.title" size="sm" @close="pendingQuestion?.answer(false)">
    <p class="whitespace-pre-line text-text-muted">{{ pendingQuestion.message }}</p>
    <template #footer>
      <Button variant="outline" @click="pendingQuestion?.answer(false)">Cancel</Button>
      <Button :variant="pendingQuestion.variant ?? 'danger'" @click="pendingQuestion?.answer(true)">
        {{ pendingQuestion.confirmText ?? "Confirm" }}
      </Button>
    </template>
  </Modal>
</template>
