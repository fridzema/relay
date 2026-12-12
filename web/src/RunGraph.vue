<script setup lang="ts">
import { computed } from "vue";
import { VueFlow, Position, MarkerType, Handle } from "@vue-flow/core";
import { Controls } from "@vue-flow/controls";
import { graphlib, layout } from "@dagrejs/dagre";
import { useQuery } from "@tanstack/vue-query";
import { api, type Flow } from "./api";
const props = defineProps<{
  workflow: string;
  version: number;
  attempt: number;
  steps: Record<string, string | number>[];
}>();
const { data, error } = useQuery({
  queryKey: ["published", props.workflow, props.version],
  queryFn: async () => {
    const versions = await api<{ version: number; definition: Flow }[]>(
      "workflows/" + props.workflow + "/versions",
    );
    const match = versions.find((v) => v.version === props.version);
    if (!match) throw Error("Missing workflow version");
    return match.definition;
  },
  staleTime: Infinity,
});
const graph = computed(() => {
  const g = new graphlib.Graph();
  g.setGraph({ rankdir: "LR", ranksep: 74, nodesep: 36 });
  g.setDefaultEdgeLabel(() => ({}));
  for (const n of data.value?.nodes || [])
    g.setNode(n.id, { width: 178, height: 78 });
  for (const edge of data.value?.edges || []) g.setEdge(edge.from, edge.to);
  layout(g);
  return g;
});
const nodes = computed(() => {
  const state = new Map(
    props.steps
      .filter((s) => s.attempt === props.attempt)
      .map((s) => [s.node, s.status]),
  );
  return (
    data.value?.nodes.map((n) => {
      const { x, y } = graph.value.node(n.id);
      return {
        id: n.id,
        position: { x, y },
        sourcePosition: Position.Right,
        targetPosition: Position.Left,
        label: n.kind + " · " + (state.get(n.id) || "pending"),
        data: { status: state.get(n.id) || "pending", kind: n.kind },
      };
    }) || []
  );
});
const edges = computed(
  () =>
    data.value?.edges.map((e, i) => ({
      id: "path-" + i,
      source: e.from,
      target: e.to,
      label: e.on,
      markerEnd: MarkerType.ArrowClosed,
      style: { stroke: e.on === "failure" ? "#cd6944" : "#008b76" },
    })) || [],
);
</script>
<template>
  <section class="panel">
    <h2>Execution graph</h2>
    <p v-if="error">Unable to retrieve the published workflow.</p>
    <div v-else-if="data" class="graph">
      <VueFlow
        :nodes="nodes"
        :edges="edges"
        :nodes-draggable="false"
        :nodes-connectable="false"
        :elements-selectable="false"
        fit-view-on-init
        :min-zoom="0.05"
      >
        <template #node-default="{ id, data: node }">
          <Handle type="target" :position="Position.Left" />
          <div class="task">
            <b>{{ node.kind }}</b><small>{{ id }}</small
            ><span class="badge" :class="node.status">{{ node.status }}</span>
          </div>
          <Handle type="source" :position="Position.Right" />
        </template>
        <Controls :show-interactive="false" />
      </VueFlow>
    </div>
    <p v-else>Loading graph…</p>
  </section>
</template>
<style scoped>
.graph {
  height: 280px;
  background: var(--bg);
}
.graph :deep(.vue-flow__node-default) {
  width: 178px;
  border: 1px solid var(--line);
  background: var(--surface);
  color: var(--ink);
  border-radius: 8px;
}
.task small {
  display: block;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  margin-bottom: 6px;
}
</style>
