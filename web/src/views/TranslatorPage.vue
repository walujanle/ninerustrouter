<script setup lang="ts">
import { defineComponent, h, ref } from "vue";

import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import { useCopyToClipboard } from "@/hooks/useCopyToClipboard";
import { get, post } from "@/utils/api";
import { attempt } from "@/utils/attempt";

const STEPS = [
	{ id: 1, label: "Client Request", file: "1_req_client.json" },
	{ id: 2, label: "Source Body", file: "2_req_source.json" },
	{ id: 3, label: "OpenAI Intermediate", file: "3_req_openai.json" },
	{ id: 4, label: "Target Request", file: "4_req_target.json" },
	{ id: 5, label: "Provider Response", file: "5_res_provider.txt" },
	{ id: 6, label: "OpenAI Response", file: "6_res_openai.txt" },
	{ id: 7, label: "Client Response", file: "7_res_client.txt" },
];

const META_COLORS: Record<string, string> = {
	blue: "bg-blue-500/10 text-blue-500",
	orange: "bg-orange-500/10 text-orange-500",
	green: "bg-green-500/10 text-green-500",
	purple: "bg-purple-500/10 text-purple-500",
};

const MetaBadge = defineComponent({
	props: {
		label: { type: String, required: true },
		value: { type: String, default: "" },
		color: { type: String, required: true },
	},
	setup(props) {
		return () =>
			h(
				"span",
				{
					class: `inline-flex items-center gap-1 px-2 py-0.5 rounded text-xs font-mono ${META_COLORS[props.color]}`,
				},
				[
					h("span", { class: "text-text-muted/70 font-sans text-[10px]" }, `${props.label}:`),
					props.value,
				],
			);
	},
});

interface TranslatorMeta {
	provider?: string;
	model?: string;
	sourceFormat?: string;
	targetFormat?: string;
}

const contents = ref<Record<number, string>>({});
const expanded = ref<Record<number, boolean>>({ 1: true });
const loading = ref<Record<string, boolean>>({});
// Detected from step 1: { provider, model, sourceFormat, targetFormat }
const meta = ref<TranslatorMeta | null>(null);

async function run(key: string, failure: string, action: () => Promise<unknown>) {
	loading.value[key] = true;
	await attempt(failure, action);
	loading.value[key] = false;
}
function setContent(id: number, val: string) {
	contents.value = { ...contents.value, [id]: val };
}
function toggle(id: number) {
	expanded.value = { ...expanded.value, [id]: !expanded.value[id] };
}
function openNext(nextId: number) {
	const next: Record<number, boolean> = {};
	for (const s of STEPS) next[s.id] = false;
	next[nextId] = true;
	expanded.value = next;
}

function isExpanded(id: number): boolean {
	return !!expanded.value[id];
}
function contentOf(id: number): string {
	return contents.value[id] || "";
}

/** Read a step back from logs/translator. */
function handleLoad(stepId: number) {
	const step = STEPS.find((s) => s.id === stepId);
	if (!step) return;
	return run(`load-${stepId}`, `Could not load ${step.file}.`, async () => {
		const { content } = await get(`/api/translator/load?file=${step.file}`, { cache: "no-store" }) as { content: string };
		setContent(stepId, content);
		if (stepId === 1) await detectMeta(content);
	});
}

/** Work out the provider and the formats from the client request. */
async function detectMeta(text: string) {
	try {
		meta.value = await translate(1, JSON.parse(text)) as TranslatorMeta;
	} catch {
		// The text is still being edited, or names no known model.
		meta.value = null;
	}
}

async function translate(step: number, body: unknown): Promise<Record<string, any>> {
	const { result } = await post("/api/translator/translate", { step, body }) as { result: Record<string, any> };
	return result;
}

/** Keep a copy on the server. The page works without it. */
function save(file: string, content: string) {
	post("/api/translator/save", { file, content }).catch(() => {});
}

function handleToOpenAI() {
	return run("toOpenAI", "Could not translate the request.", async () => {
		const raw = contentOf(1);
		const body = JSON.parse(raw);
		save("1_req_client.json", raw);
		save(
			"2_req_source.json",
			JSON.stringify({ timestamp: new Date().toISOString(), headers: {}, body: body.body || body }, null, 2),
		);
		const result = await translate(2, body);
		setContent(3, JSON.stringify(result.body, null, 2));
		openNext(3);
	});
}

function handleToTarget() {
	return run("toTarget", "Could not build the provider request.", async () => {
		const raw = contentOf(3);
		// Kept in step 4, so Send works on a loaded file too.
		const target = { provider: meta.value?.provider, model: meta.value?.model };
		const body = { ...JSON.parse(raw), ...target };
		save("3_req_openai.json", raw);
		const result = await translate(3, body);
		setContent(4, JSON.stringify({ ...result, ...target }, null, 2));
		openNext(4);
	});
}

function handleSend() {
	return run("send", "Could not send the request.", async () => {
		const raw = contentOf(4);
		const step4 = JSON.parse(raw);
		save("4_req_target.json", raw);
		const provider = step4.provider || meta.value?.provider;
		const model = step4.model || meta.value?.model;
		if (!provider || !model) throw new Error("Fill in step 1 first, so the provider and model are known.");

		const res = await fetch("/api/translator/send", {
			method: "POST",
			headers: { "Content-Type": "application/json" },
			body: JSON.stringify({ provider, model, body: step4.body || step4 }),
		});
		const text = await res.text();
		if (!res.ok) {
			let reason = text;
			try { reason = JSON.parse(text).error || text; } catch { /* plain text */ }
			throw new Error(reason || `The server answered ${res.status}.`);
		}
		setContent(5, text);
		openNext(5);
		save("5_res_provider.txt", text);
	});
}

const { copied, copy } = useCopyToClipboard();

function handleCopy(id: number) {
	const content = contents.value[id];
	if (!content) return;
	copy(content, `translator-step-${id}`);
}

function handleFormat(id: number) {
	try {
		const obj = JSON.parse(contents.value[id]);
		setContent(id, JSON.stringify(obj, null, 2));
	} catch {
		// Not JSON, so there is nothing to format.
	}
}

function handleEditorChange(id: number, value: string | undefined) {
	setContent(id, value || "");
	if (id === 1) detectMeta(value || "");
}
</script>

<template>
  <div class="space-y-3">
    <!-- Header -->
    <div class="flex flex-wrap items-center justify-between gap-3 mb-2">
      <div v-if="meta" class="flex items-center gap-2 flex-wrap justify-end">
        <MetaBadge label="src" :value="meta.sourceFormat" color="blue" />
        <AppIcon name="arrow_forward" class="text-text-muted text-[14px]" />
        <MetaBadge label="dst" :value="meta.targetFormat" color="orange" />
        <MetaBadge label="provider" :value="meta.provider" color="green" />
        <MetaBadge label="model" :value="meta.model" color="purple" />
      </div>
    </div>

    <Card v-for="step in STEPS" :key="step.id">
      <div class="space-y-3">
        <!-- Step header -->
        <div class="flex flex-wrap items-center justify-between gap-3">
          <h2 class="min-w-0 flex-auto">
          <button
            type="button"
            :aria-expanded="isExpanded(step.id)"
            class="flex w-full flex-wrap items-center gap-2 text-left group wrap-anywhere"
            @click="toggle(step.id)"
          >
            <AppIcon
              :name="isExpanded(step.id) ? 'expand_more' : 'chevron_right'"
              class="text-[20px] text-text-muted group-hover:text-primary transition-colors"
            />
            <span class="text-xs font-mono text-text-muted w-4">{{ step.id }}</span>
            <span class="text-sm font-semibold text-text-main">{{ step.label }}</span>
            <span class="text-xs text-text-muted font-mono">{{ step.file }}</span>
            <span v-if="contentOf(step.id)" class="text-xs text-green-500">({{ contentOf(step.id).length }} chars)</span>
          </button>
          </h2>
          <div v-if="!isExpanded(step.id)" class="flex gap-1 shrink-0">
            <Button
              size="sm"
              variant="ghost"
              icon="folder_open"
              :aria-label="`Load ${step.label}`"
              :loading="loading[`load-${step.id}`]"
              @click="handleLoad(step.id)"
            />
            <Button
              v-if="step.id === 1"
              size="sm"
              icon="arrow_forward"
              :loading="loading.toOpenAI"
              @click="handleToOpenAI"
            >
              OpenAI
            </Button>
            <Button
              v-else-if="step.id === 3"
              size="sm"
              icon="arrow_forward"
              :loading="loading.toTarget"
              @click="handleToTarget"
            >
              Target
            </Button>
            <Button v-else-if="step.id === 4" size="sm" icon="send" :loading="loading.send" @click="handleSend">
              Send
            </Button>
          </div>
        </div>

        <!-- Expanded content -->
        <template v-if="isExpanded(step.id)">
          <div class="border border-border rounded-lg overflow-hidden">
            <textarea
              :id="`translator-step-${step.id}`"
              :aria-label="`${step.label} (${step.file})`"
              spellcheck="false"
              class="w-full h-100 p-3 bg-bg-alt text-text-main font-mono text-xs leading-relaxed resize-y outline-none focus-visible:ring-2 focus-visible:ring-primary/40"
              :value="contentOf(step.id)"
              @input="handleEditorChange(step.id, ($event.target as HTMLTextAreaElement).value)"
            />
          </div>
          <div class="flex gap-2 flex-wrap">
            <Button
              size="sm"
              variant="outline"
              icon="folder_open"
              :aria-label="`Load ${step.label}`"
              :loading="loading[`load-${step.id}`]"
              @click="handleLoad(step.id)"
            >
              Load
            </Button>
            <Button size="sm" variant="outline" icon="data_object" @click="handleFormat(step.id)">Format</Button>
            <Button size="sm" variant="outline" :icon="copied === `translator-step-${step.id}` ? 'check' : 'content_copy'" @click="handleCopy(step.id)">Copy</Button>
            <Button
              v-if="step.id === 1"
              size="sm"
              icon="arrow_forward"
              :loading="loading.toOpenAI"
              @click="handleToOpenAI"
            >
              OpenAI
            </Button>
            <Button
              v-else-if="step.id === 3"
              size="sm"
              icon="arrow_forward"
              :loading="loading.toTarget"
              @click="handleToTarget"
            >
              Target
            </Button>
            <Button v-else-if="step.id === 4" size="sm" icon="send" :loading="loading.send" @click="handleSend">
              Send
            </Button>
          </div>
        </template>
      </div>
    </Card>
  </div>
</template>
