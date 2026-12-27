<script setup lang="ts">
import type { Edge, EdgeTypesObject, Node, NodeTypesObject } from "@xyflow/vue";
import { BaseEdge, getBezierPath, Handle, Panel, Position, VueFlow, type VueFlowInstance } from "@xyflow/vue";
import "@xyflow/vue/base.css";
import { computed, defineComponent, h, onBeforeUnmount, onMounted, type PropType, ref, shallowRef, useTemplateRef, watch } from "vue";

import { useProviders } from "@/constants/providers";
import { getProviderIconSrc, markProviderIconMissing } from "@/utils/providerIcon";

const HANDLE_CLASS = "!bg-transparent !border-0 !w-0 !h-0";

type ProviderNodeData = {
	label: string;
	color: string;
	imageUrl: string | null;
	textIcon: string;
	provider: string;
};

const HANDLE_POSITIONS = [Position.Top, Position.Bottom, Position.Left, Position.Right] as const;
const HANDLE_IDS = ["top", "bottom", "left", "right"] as const;

// Custom provider node - rectangle with image + name
const ProviderNode = defineComponent({
	name: "ProviderNode",
	props: { data: { type: Object as PropType<ProviderNodeData>, required: true } },
	setup(props) {
		const imgError = ref(false);
		return () => {
			const { label, color, imageUrl, textIcon, provider } = props.data;
			const active = activeSet.value.has(provider);
			const showImg = imageUrl && !imgError.value;
			return h(
				"div",
				{
					class:
						"flex items-center gap-2.5 px-4 py-2.5 rounded-lg border-2 bg-surface",
					style: {
						borderColor: active ? color : "var(--color-border)",
						minWidth: "150px",
					},
				},
				[
					...HANDLE_POSITIONS.map((position, i) =>
						h(Handle, { key: position, type: "target", position, id: HANDLE_IDS[i], class: HANDLE_CLASS, "aria-hidden": "true" }),
					),
					h(
						"div",
						{
							class: "w-8 h-8 rounded-md flex items-center justify-center shrink-0",
							style: { backgroundColor: `${color}15` },
						},
						[
							showImg
								? h("img", {
										src: imageUrl as string,
										alt: "",
										class: "w-6 h-6 rounded-sm object-contain",
										loading: "lazy",
										decoding: "async",
										onError: () => {
											const m = imageUrl?.match(/^\/providers\/([^/]+)\.png$/i);
											if (m) markProviderIconMissing(m[1]);
											imgError.value = true;
										},
									})
								: h("span", { class: "text-sm font-bold", style: { color } }, textIcon),
						],
					),
					h(
						"span",
						{ class: "text-base font-medium truncate" },
						label,
					),
					active ? h("span", { class: "text-xs font-medium text-success" }, "Active") : null,
				],
			);
		};
	},
});

const RouterNode = defineComponent({
	name: "RouterNode",
	setup() {
		return () => {
			const activeCount = activeSet.value.size;
			return h(
				"div",
				{ class: "relative flex items-center justify-center px-5 py-3 rounded-lg border-2 border-primary bg-surface" },
				[
					...HANDLE_POSITIONS.map((position, i) =>
						h(Handle, { key: position, type: "source", position, id: HANDLE_IDS[i], class: HANDLE_CLASS, "aria-hidden": "true" }),
					),
					h("img", {
						src: "/favicon.svg",
						alt: "",
						class: "w-6 h-6 mr-2",
						loading: "lazy",
						decoding: "async",
					}),
					h("span", { class: "text-sm font-semibold text-primary" }, "NineRustRouter"),
					activeCount > 0
						? h(
								"span",
								{ class: "ml-2 px-1.5 py-0.5 rounded-full bg-brand-700 text-white text-xs font-semibold" },
								activeCount,
							)
						: null,
				],
			);
		};
	},
});

const TopologyEdge = defineComponent({
	name: "TopologyEdge",
	props: {
		id: { type: String, required: true },
		sourceX: { type: Number, required: true },
		sourceY: { type: Number, required: true },
		targetX: { type: Number, required: true },
		targetY: { type: Number, required: true },
		sourcePosition: { type: String as PropType<Position>, required: true },
		targetPosition: { type: String as PropType<Position>, required: true },
		data: { type: Object as PropType<{ provider: string }>, required: true },
	},
	setup(props) {
		return () => {
			const [edgePath] = getBezierPath({
				sourceX: props.sourceX,
				sourceY: props.sourceY,
				sourcePosition: props.sourcePosition,
				targetX: props.targetX,
				targetY: props.targetY,
				targetPosition: props.targetPosition,
			});
			const provider = props.data.provider;
			const active = activeSet.value.has(provider);
			const stroke = active ? "var(--color-success)"
				: provider === errorKey.value ? "var(--color-danger)"
				: provider === lastKey.value ? "var(--color-warning)"
				: "var(--color-border)";
			return h(BaseEdge, {
				id: props.id,
				path: edgePath,
				style: { stroke, strokeWidth: active ? 3 : 1.5 },
			});
		};
	},
});

const props = withDefaults(
	defineProps<{
		providers?: Array<Record<string, any>>;
		activeRequests?: Array<Record<string, any>>;
		lastProvider?: string;
		errorProvider?: string;
	}>(),
	{ providers: () => [], activeRequests: () => [], lastProvider: "", errorProvider: "" },
);

const { AI_PROVIDERS } = useProviders();

const containerRef = useTemplateRef<HTMLDivElement>("container");

function getProviderConfig(providerId: string) {
	return AI_PROVIDERS[providerId] || { color: "#6b7280", name: providerId };
}

const activeSet = computed(() => new Set(props.activeRequests.map((r) => r.provider?.toLowerCase()).filter(Boolean)));
const lastKey = computed(() => props.lastProvider?.toLowerCase() || "");
const errorKey = computed(() => props.errorProvider?.toLowerCase() || "");

// Place N nodes evenly along an ellipse around the router center.
function buildLayout(
	providers: Array<Record<string, any>>,
): { nodes: Node[]; edges: Edge[] } {
	const nodeW = 180;
	const nodeH = 30;
	const routerW = 120;
	const routerH = 44;
	const nodeGap = 24;

	const count = providers.length;

	const minRx = ((nodeW + nodeGap) * count) / (2 * Math.PI);
	const rx = Math.max(320, minRx);
	const ry = Math.max(200, rx * 0.55);
	if (count === 0) {
		return {
			nodes: [{ id: "router", type: "router", position: { x: 0, y: 0 }, data: {}, draggable: false }],
			edges: [],
		};
	}

	const nodes: Node[] = [];
	const edges: Edge[] = [];

	nodes.push({
		id: "router",
		type: "router",
		position: { x: -routerW / 2, y: -routerH / 2 },
		data: {},
		draggable: false,
	});

	providers.forEach((p, i) => {
		const config = getProviderConfig(p.provider);
		const provider = p.provider.toLowerCase();
		const nodeId = `provider-${p.provider}`;
		const data: ProviderNodeData = {
			label: (config.name !== p.provider ? config.name : null) || p.nodeName || p.name || p.provider,
			color: config.color || "#6b7280",
			imageUrl: getProviderIconSrc(p.provider),
			textIcon: config.textIcon || (p.provider || "?").slice(0, 2).toUpperCase(),
			provider,
		};

		// Distribute evenly starting from top (−π/2), clockwise
		const angle = -Math.PI / 2 + (2 * Math.PI * i) / count;
		const cx = rx * Math.cos(angle);
		const cy = ry * Math.sin(angle);

		// Pick router handle closest to the node direction
		let sourceHandle: string;
		let targetHandle: string;
		if (Math.abs(angle + Math.PI / 2) < Math.PI / 4 || Math.abs(angle - (3 * Math.PI) / 2) < Math.PI / 4) {
			sourceHandle = "top";
			targetHandle = "bottom";
		} else if (Math.abs(angle - Math.PI / 2) < Math.PI / 4) {
			sourceHandle = "bottom";
			targetHandle = "top";
		} else if (cx > 0) {
			sourceHandle = "right";
			targetHandle = "left";
		} else {
			sourceHandle = "left";
			targetHandle = "right";
		}

		nodes.push({
			id: nodeId,
			type: "provider",
			position: { x: cx - nodeW / 2, y: cy - nodeH / 2 },
			data,
			draggable: false,
		});

		edges.push({
			id: `e-${nodeId}`,
			type: "topology",
			source: "router",
			sourceHandle,
			target: nodeId,
			targetHandle,
			animated: false,
			data: { provider },
		});
	});

	return { nodes, edges };
}

const layout = computed(() => buildLayout(props.providers));
const nodes = computed(() => layout.value.nodes);
const edges = computed(() => layout.value.edges);

const nodeTypes = { provider: ProviderNode, router: RouterNode } as unknown as NodeTypesObject;
const edgeTypes = { topology: TopologyEdge } as unknown as EdgeTypesObject;

const fitOpts = { padding: "8.33%", duration: 0 } as const;
const flow = shallowRef<VueFlowInstance | null>(null);
let resizeObserver: ResizeObserver | null = null;
let fitTimer: ReturnType<typeof setTimeout> | undefined;

function fit() {
	flow.value?.fitView(fitOpts);
}

function onFlowInit(instance: VueFlowInstance) {
	flow.value = instance;
	refit();
}

function refit() {
	clearTimeout(fitTimer);
	fitTimer = setTimeout(fit, 50);
}

onMounted(() => {
	const el = containerRef.value;
	if (el) {
		resizeObserver = new ResizeObserver(refit);
		resizeObserver.observe(el);
	}
});

onBeforeUnmount(() => {
	clearTimeout(fitTimer);
	resizeObserver?.disconnect();
});

watch(() => nodes.value.length, refit);
</script>

<template>
  <div ref="container" class="h-80 w-full min-w-0 overflow-hidden rounded-xl border border-border bg-surface sm:h-120">
    <VueFlow
      :nodes="nodes"
      :edges="edges"
      :node-types="nodeTypes"
      :edge-types="edgeTypes"
      fit-view
      :fit-view-options="fitOpts"
      :min-zoom="0.1"
      :max-zoom="2"
      pan-on-drag
      zoom-on-scroll
      zoom-on-pinch
      zoom-on-double-click
      :prevent-scrolling="false"
      :nodes-draggable="false"
      :nodes-connectable="false"
      :elements-selectable="false"
      @init="onFlowInit"
    >
      <Panel position="bottom-left" class="vue-flow-controls-custom flex flex-col">
        <button type="button" aria-label="Zoom in" @click="flow?.zoomIn()">+</button>
        <button type="button" aria-label="Zoom out" @click="flow?.zoomOut()">−</button>
        <button type="button" aria-label="Fit view" @click="fit()">⤢</button>
      </Panel>
    </VueFlow>
  </div>
</template>
