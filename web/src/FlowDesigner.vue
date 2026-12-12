<script setup lang="ts">
const FileBlob = Blob;
import { computed, ref, nextTick } from "vue";
import {
  VueFlow,
  Handle,
  Position,
  useVueFlow,
  type Connection,
  type Node,
} from "@vue-flow/core";
import { Background } from "@vue-flow/background";
import { Controls } from "@vue-flow/controls";
import { MiniMap } from "@vue-flow/minimap";
import {
  Plus,
  Trash2,
  Copy,
  Undo2,
  Redo2,
  Upload,
  Save,
  LayoutPanelTop,
  Download,
} from "@lucide/vue";
import { graphlib, layout } from "@dagrejs/dagre";
import { parse, stringify } from "yaml";
import {
  api,
  act,
  error,
  save,
  busy,
  validLink,
  type Flow,
  type Processor,
  type Step,
  type Link,
} from "./api";
const props = defineProps<{
  initial?: Flow;
  processors: Processor[];
  id?: string;
}>();
const emit = defineEmits<{ saved: [id: string, published: boolean] }>();
const flow = ref<Flow>(
  props.initial
    ? JSON.parse(JSON.stringify(props.initial))
    : {
        schema: 1,
        watch: {},
        name: "Untitled workflow",
        source: null,
        concurrency: 1,
        attempts: 3,
        nodes: [],
        edges: [],
      },
);
flow.value.watch ??= {};
const { fitView } = useVueFlow();
const history = ref<string[]>([]),
  future = ref<string[]>([]),
  search = ref(""),
  selected = ref(""),
  edge = ref(-1);
const step = computed(() =>
  flow.value.nodes.find((n) => n.id === selected.value),
);
const spec = computed(() =>
  props.processors.find((p) => p.id === step.value?.kind),
);
const link = computed(() => flow.value.edges[edge.value]);
function remember() {
  history.value.push(JSON.stringify(flow.value));
  if (history.value.length > 80) history.value.shift();
  future.value = [];
}
function revert(back: boolean) {
  const [from, to] = back
    ? [history.value, future.value]
    : [future.value, history.value];
  to.push(JSON.stringify(flow.value));
  flow.value = JSON.parse(from.pop()!);
  select("");
}
function select(id: string, index = -1) {
  selected.value = id;
  edge.value = index;
}
function add(p: Processor, copy?: Step) {
  remember();
  const config: Step["config"] = {};
  for (const [key, field] of Object.entries(p.schema.properties || {}))
    if (field.default !== undefined) config[key] = field.default;
    else if (field.enum?.length) config[key] = field.enum[0];
  const id = "n" + crypto.randomUUID().slice(0, 8);
  const last = flow.value.nodes.at(-1);
  flow.value.nodes.push({
    id,
    timeout: copy?.timeout ?? 300,
    kind: p.id,
    config: copy ? { ...copy.config } : config,
    x: 40,
    y: last ? last.y + 140 : 40,
  });
  select(id);
  zoom();
}
function zoom() {
  nextTick(() =>
    setTimeout(() => fitView({ padding: 0.25, maxZoom: 1.15 }), 60),
  );
}
function arrange() {
  remember();
  const g = new graphlib.Graph().setGraph({}).setDefaultEdgeLabel(() => ({}));
  for (const n of flow.value.nodes) g.setNode(n.id, { width: 176, height: 84 });
  for (const e of flow.value.edges) g.setEdge(e.from, e.to);
  layout(g);
  for (const n of flow.value.nodes) {
    const { x, y } = g.node(n.id);
    n.x = x;
    n.y = y;
  }
  zoom();
}
const nodes = computed(() =>
  flow.value.nodes.map((n) => ({
    id: n.id,
    position: { x: n.x, y: n.y },
    type: "step",
    data: {
      label: props.processors.find((p) => p.id === n.kind)?.name || n.kind,
    },
  })),
);
const edges = computed(() =>
  flow.value.edges.map((e, i) => ({
    id: String(i),
    source: e.from,
    target: e.to,
    sourceHandle: e.on,
    label: e.on,
    style: {
      stroke: e.on === "failure" ? "#d34848" : "#009578",
      strokeWidth: 2,
    },
  })),
);
function connect(c: Connection) {
  const on = c.sourceHandle === "failure" ? "failure" : "success";
  if (!validLink(flow.value.edges, c.source, c.target, on)) {
    error.value = "Connection would duplicate a route or create a cycle.";
    return;
  }
  remember();
  flow.value.edges.push({ from: c.source, to: c.target, on });
}
function move(n: Node) {
  remember();
  Object.assign(
    flow.value.nodes.find((s) => s.id === n.id)!,
    n.position,
  );
}
function remove() {
  if (!confirm("Remove this selection and its connections?")) return;
  remember();
  flow.value.nodes = flow.value.nodes.filter((n) => n.id !== selected.value);
  flow.value.edges = flow.value.edges.filter(
    (e, i) =>
      i !== edge.value && e.from !== selected.value && e.to !== selected.value,
  );
  select("");
}
function validate() {
  act(async () => {
    await api("workflows/validate", "POST", flow.value);
    alert("Workflow is valid.");
  });
}
function submit(publish: boolean) {
  act(async () => {
    if (
      publish &&
      flow.value.nodes.some((n) => n.config.overwrite) &&
      !confirm(
        "This workflow may overwrite existing destination files. Publish?",
      )
    )
      return;
    const path = "workflows" + (props.id ? "/" + props.id : "");
    const result = await api<{ id: string; revision: string }>(
      path,
      props.id ? "PUT" : "POST",
      flow.value,
    );
    const id = props.id || result.id;
    if (publish) {
      try {
        await api(
          "workflows/" + id + "/publish?revision=" + result.revision,
          "POST",
        );
      } catch (e) {
        emit("saved", id, false);
        throw e;
      }
    }
    emit("saved", id, publish);
  });
}
function load(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  if (!file) return;
  act(async () => {
    if (file.size > 500000) throw Error("Definition exceeds 500 KB");
    const value = parse(await file.text(), { maxAliasCount: 0 });
    if (
      value?.schema !== 1 ||
      !Array.isArray(value.nodes) ||
      !Array.isArray(value.edges) ||
      value.nodes.some((n: Step) => !n?.id || !n.kind) ||
      value.edges.some((e: Link) => !e?.from || !e.to)
    )
      throw Error("Expected a Relay schema 1 workflow");
    remember();
    value.watch ??= {};
    value.concurrency ??= 2;
    value.attempts ??= 3;
    value.nodes.forEach((n: Step, i: number) => {
      n.config ??= {};
      n.timeout ??= 300;
      n.x ??= 40;
      n.y ??= 40 + 140 * i;
    });
    value.edges.forEach((e: Link) => (e.on ??= "success"));
    await api("workflows/validate", "POST", value);
    flow.value = value;
    select("");
    zoom();
  });
  input.value = "";
}
</script>
<template>
  <div class="row wrap toolbar">
    <button :disabled="!history.length" title="Undo" @click="revert(true)">
      <Undo2 /></button
    ><button :disabled="!future.length" title="Redo" @click="revert(false)">
      <Redo2 /></button
    ><button @click="arrange" title="Auto layout"><LayoutPanelTop /></button>
    <button @click="($refs.input as HTMLInputElement).click()">
      <Upload /> Import</button
    ><input hidden type="file" ref="input" @change="load" />
    <button
      v-for="ext in ['yaml', 'json']"
      :key="ext"
      @click="
        save(
          new FileBlob([
            ext === 'yaml' ? stringify(flow) : JSON.stringify(flow, null, 2),
          ]),
          'workflow.' + ext,
        )
      "
    >
      <Download />{{ ext.toUpperCase() }}
    </button>
    <button :disabled="busy" @click="validate">Validate</button
    ><button :disabled="busy" @click="submit(false)"><Save /> Save draft</button
    ><button class="primary" :disabled="busy" @click="submit(true)">
      Publish
    </button>
  </div>
  <div class="designer panel">
    <section>
      <label
        >Workflow name<input v-model="flow.name" @focus="remember"
      /></label>
      <label
        >Inbox subfolder<input
          :value="flow.source"
          placeholder="Manual only"
          @focus="remember"
          @input="
            flow.source = ($event.target as HTMLInputElement).value || null
          "
      /></label>
      <div class="row">
        <label
          >Concurrency<input
            type="number"
            min="1"
            v-model.number="flow.concurrency"
            @focus="remember" /></label
        ><label
          >Attempts<input
            type="number"
            min="1"
            v-model.number="flow.attempts"
            @focus="remember"
        /></label>
      </div>
      <details v-if="flow.source">
        <summary>Hotfolder options</summary>
        <label
          >Include glob<input
            :value="flow.watch.include"
            @focus="remember"
            @input="
              flow.watch.include =
                ($event.target as HTMLInputElement).value || null
            "
        /></label>
        <label
          >Exclude glob<input
            :value="flow.watch.exclude"
            @focus="remember"
            @input="
              flow.watch.exclude =
                ($event.target as HTMLInputElement).value || null
            "
        /></label>
        <label
          ><input
            type="checkbox"
            v-model="flow.watch.recursive"
            @focus="remember"
          />
          Include subfolders</label
        >
        <label
          ><input
            type="checkbox"
            v-model="flow.watch.ready_marker"
            @focus="remember"
          />
          Require ready marker</label
        >
        <label
          >Maximum bytes<input
            type="number"
            min="1"
            :value="flow.watch.max_bytes"
            @focus="remember"
            @input="
              flow.watch.max_bytes =
                Number(($event.target as HTMLInputElement).value) || null
            "
        /></label>
      </details>
      <h3>Add a step</h3>
      <input
        aria-label="Find processor"
        placeholder="Find processor…"
        v-model="search"
      />
      <button
        class="picker"
        v-for="p in processors.filter((p) =>
          (p.name + p.id).toLowerCase().includes(search.toLowerCase()),
        )"
        :key="p.id"
        @click="add(p)"
      >
        <Plus />{{ p.name }}
      </button>
    </section>
    <div class="canvas">
      <VueFlow
        :nodes="nodes"
        :edges="edges"
        :delete-key-code="null"
        :snap-to-grid="true"
        :snap-grid="[10, 10]"
        fit-view-on-init
        @connect="connect"
        @node-click="select($event.node.id)"
        @edge-click="select('', Number($event.edge.id))"
        @pane-click="select('')"
        @node-drag-stop="move($event.node)"
      >
        <Background /><Controls :show-interactive="false" /><MiniMap />
        <template #node-step="{ id, data }"
          ><div class="node" :class="{ active: id === selected }">
            <Handle type="target" :position="Position.Top" /><b>{{
              data.label
            }}</b
            ><small>{{ id }}</small>
            <div class="ports"><span>Success</span><span>Failure</span></div>
            <Handle
              id="success"
              type="source"
              :position="Position.Bottom"
              style="left: 25%; background: #00896b"
            /><Handle
              id="failure"
              type="source"
              :position="Position.Bottom"
              style="left: 75%; background: #d34848"
            /></div
        ></template>
      </VueFlow>
    </div>
    <section v-if="step && spec">
      <h3>{{ spec.name }}</h3>
      <p>{{ spec.description }}</p>
      <label
        >Timeout (seconds)<input
          type="number"
          min="1"
          v-model.number="step.timeout"
          @focus="remember"
      /></label>
      <label v-for="(field, key) in spec.schema.properties" :key="key"
        >{{ key }} {{ spec.schema.required?.includes(key) ? "*" : "" }}
        <select v-if="field.enum" v-model="step.config[key]" @focus="remember">
          <option v-for="item in field.enum" :key="item">{{ item }}</option>
        </select>
        <input
          v-else-if="field.type === 'boolean'"
          type="checkbox"
          v-model="step.config[key]"
          @focus="remember"
        />
        <input
          v-else-if="['number', 'integer'].includes(field.type)"
          type="number"
          v-model.number="step.config[key]"
          :min="field.minimum"
          :max="field.maximum"
          @focus="remember"
        />
        <input v-else v-model="step.config[key]" @focus="remember" /><small>{{
          field.description
        }}</small></label
      >
      <div class="row">
        <button @click="add(spec, step)"><Copy /> Duplicate</button
        ><button title="Remove node" @click="remove"><Trash2 /></button>
      </div>
    </section>
    <section v-else-if="link">
      <label
        >Route<select v-model="link.on" @focus="remember">
          <option>success</option>
          <option>failure</option>
        </select></label
      ><button @click="remove">Remove route</button>
    </section>
    <section v-else>
      <h3>Connect steps</h3>
      <p>
        Choose a processor to add it. Drag a success or failure port to the top
        of the next step. Select a step or route to edit it.
      </p>
    </section>
  </div>
</template>
