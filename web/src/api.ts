import { ref } from "vue";
export interface Step {
  id: string;
  kind: string;
  timeout?: number;
  config: Record<string, string | number | boolean>;
  x: number;
  y: number;
}
export interface Link {
  from: string;
  to: string;
  on: "success" | "failure";
}
export interface Flow {
  schema: 1;
  watch: {
    recursive?: boolean;
    ready_marker?: boolean;
    max_bytes?: number | null;
    include?: string | null;
    exclude?: string | null;
  };
  name: string;
  source: string | null;
  concurrency: number;
  attempts: number;
  nodes: Step[];
  edges: Link[];
}
export interface Workflow {
  id: string;
  name: string;
  draft: Flow;
  published: number | null;
  paused: boolean;
}
export interface Processor {
  id: string;
  name: string;
  description: string;
  category: string;
  schema: {
    properties?: Record<
      string,
      {
        type: string;
        description?: string;
        default?: number | string | boolean;
        enum?: string[];
        minimum?: number;
        maximum?: number;
      }
    >;
    required?: string[];
  };
}
export const token = ref(""),
  error = ref(""),
  busy = ref(false);
export async function api<T = unknown>(
  path: string,
  method = "GET",
  data?: unknown,
  download = false,
): Promise<T> {
  const raw = data instanceof File;
  const response = await fetch("/api/v1/" + path, {
    method,
    headers: {
      ...(token.value ? { Authorization: "Bearer " + token.value } : {}),
      ...(data && !raw ? { "Content-Type": "application/json" } : {}),
    },
    body: raw ? data : JSON.stringify(data),
  });
  if (!response.ok) {
    if (response.status === 401) token.value = "";
    throw new Error(
      (await response.json().catch(() => ({}))).error || response.statusText,
    );
  }
  if (download) return (await response.blob()) as T;
  const text = await response.text();
  return text && response.headers.get("content-type")?.includes("json")
    ? JSON.parse(text)
    : (text as T);
}
export async function act(task: () => Promise<unknown>) {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    await task();
  } catch (e) {
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}
export function save(file: Blob, name: string) {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(file);
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}
export function validLink(edges: Link[], from: string, to: string, on: string) {
  const visited = new Set([to]);
  for (const node of visited)
    for (const edge of edges) if (edge.from === node) visited.add(edge.to);
  return (
    !visited.has(from) &&
    !edges.some(
      (edge) => edge.from === from && edge.to === to && edge.on === on,
    )
  );
}
