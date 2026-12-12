<script setup lang="ts">
const FileBlob = Blob;
import { computed, ref, watch, nextTick } from "vue";
import { useRouter, useRoute } from "vue-router";
import { useQuery, useQueryClient } from "@tanstack/vue-query";
import {
  DatabaseBackup,
  LayoutDashboard,
  Workflow as Branch,
  Logs,
  Inbox,
  HardDrive,
  ShieldAlert,
  Boxes,
  Users,
  History,
  Activity,
  Sun,
  Moon,
  LogOut,
  Menu,
  Plus,
  Play,
  Copy,
  Pause,
  Download,
  ArrowRight,
  File,
  ChevronsRight,
  Settings,
  FileSearch,
  FolderOutput,
  X,
  RefreshCw,
} from "@lucide/vue";
import {
  api,
  act,
  token,
  busy,
  error,
  save,
  type Workflow,
  type Flow,
  type Processor,
} from "./api";
import { KeyRound } from "@lucide/vue";
import { defineAsyncComponent } from "vue";
const Designer = defineAsyncComponent(() => import("./FlowDesigner.vue"));
const RunGraph = defineAsyncComponent(() => import("./RunGraph.vue"));
const router = useRouter(),
  route = useRoute(),
  client = useQueryClient();
const page = computed(() => String(route.params.page || "overview")),
  id = computed(() => String(route.params.id || ""));
const nav = [
  ["overview", "Overview", LayoutDashboard],
  ["workflows", "Workflows", Branch],
  ["jobs", "Jobs", Logs],
  ["sources", "Sources", Inbox],
  ["destinations", "Destinations", FolderOutput],
  ["artifacts", "Artifacts", File],
  ["quarantine", "Quarantine", ShieldAlert],
  ["processors", "Processors", Boxes],
  ["users", "Users", Users],
  ["credentials", "Credentials", KeyRound],
  ["audit", "Audit log", History],
  ["stats", "System health", Activity],
  ["backups", "Backups", DatabaseBackup],
  ["settings", "Settings", Settings],
] as const;
const title = computed(() =>
  page.value === "designer"
    ? id.value
      ? "Edit workflow"
      : "New workflow"
    : page.value === "versions"
      ? "Version history"
      : page.value === "jobs" && id.value
        ? "Job details"
        : nav.find((n) => n[0] === page.value)?.[1] || "Overview",
);
const dark = ref(localStorage.theme === "dark"),
  open = ref(false),
  role = ref(""),
  username = ref(""),
  password = ref(""),
  editing = ref<number | null>(null),
  enabledAccount = ref(true),
  newUser = ref(""),
  newRole = ref("viewer"),
  newPass = ref(""),
  offset = ref(0),
  search = ref(""),
  upload = ref(""),
  status = ref("");
const admin = computed(() => role.value === "admin");
watch(
  dark,
  (v) => {
    document.documentElement.classList.toggle("dark", v);
    localStorage.theme = v ? "dark" : "light";
  },
  { immediate: true },
);
watch(
  () => route.fullPath,
  () => {
    clearAccount();
    open.value = false;
    offset.value = 0;
    search.value = "";
    status.value = "";
    nextTick(() => document.querySelector("h1")?.focus());
  },
);
const setup = useQuery({
  queryKey: ["setup"],
  queryFn: () => api<{ required: boolean }>("setup"),
  enabled: computed(() => !token.value),
  retry: 1,
});
function login() {
  act(async () => {
    const r = await api<{ token: string; role: string }>(
      setup.data.value?.required ? "setup" : "login",
      "POST",
      { username: username.value, password: password.value },
    );
    password.value = "";
    role.value = r.role;
    token.value = r.token;
  });
}
function logout() {
  act(async () => {
    try {
      await api("logout", "POST");
    } finally {
      token.value = "";

      router.push("/");
    }
  });
}
watch(
  token,
  (v) => {
    if (!v) {
      client.removeQueries({ predicate: (q) => q.queryKey[0] !== "setup" });
      client.setQueryData(["setup"], { required: false });
      clearAccount();
      role.value = "";
      upload.value = "";
    }
  },
  { flush: "sync" },
);
const refresh = () => client.invalidateQueries();
interface Stats {
  jobs: number;
  workflows: number;
  bytes: number;
  free: number;
  counts: Record<string, number>;
}
interface Job {
  id: string;
  artifact: string;
  workflow: string;
  version: number;
  status: string;
  attempt: number;
  error: string | null;
  created: number;
  steps: Entry[];
  events: Entry[];
  outputs: Entry[];
}
type Entry = Record<string, string | number>;
function useData<T>(
  path: () => string,
  enabled: () => boolean = () => true,
  interval = 5000,
) {
  const key = computed(() => path());
  return useQuery({
    queryKey: [key],
    queryFn: () => api<T>(key.value),
    enabled: computed(() => !!token.value && enabled()),
    refetchInterval: interval,
    retry: 1,
  });
}
const { data: stats, error: statsError } = useData<Stats>(() => "stats");
const { data: flowList, error: flowError } = useData<Workflow[]>(
  () => "workflows?limit=500",
  () => admin.value,
);
const flows = computed(() => (admin.value ? flowList.value : []));
const { data: processors, error: procError } = useData<Processor[]>(
  () => "processors",
  () => ["processors", "designer"].includes(page.value),
  60000,
);
const paged = computed(
  () =>
    ["jobs", "quarantine", "artifacts", "audit"].includes(page.value) &&
    !id.value,
);
const { data: jobs, error: jobError } = useData<Job[]>(
  () =>
    "jobs?limit=50&offset=" +
    offset.value +
    (page.value === "quarantine"
      ? "&status=quarantined"
      : status.value
        ? "&status=" + status.value
        : ""),
  () => ["overview", "jobs", "quarantine"].includes(page.value) && !id.value,
  2200,
);
const { data: job, error: detailError } = useData<Job>(
  () => "jobs/" + encodeURIComponent(id.value),
  () => page.value === "jobs" && !!id.value,
  1800,
);
const { data: versions, error: versionError } = useData<
  { version: number; definition: Flow }[]
>(
  () => "workflows/" + encodeURIComponent(id.value) + "/versions",
  () => page.value === "versions",
);
const { data: entries, error: entryError } = useData<Entry[]>(
  () =>
    ["credentials", "users", "audit", "artifacts", "sources"].includes(
      page.value,
    )
      ? page.value + (paged.value ? "?limit=50&offset=" + offset.value : "")
      : "unused",
  () =>
    ["credentials", "users", "audit", "artifacts", "sources"].includes(
      page.value,
    ),
);
const { data: backups, error: backupError } = useData<
  { id: string; created: number }[]
>(
  () => "backups",
  () => admin.value && page.value === "backups",
);
const backupNotice = ref("");
function snapshot(id?: string) {
  if (
    !confirm(
      id
        ? "Restore to a new inactive directory? This requires free space for another copy."
        : "Create a verified snapshot? New uploads and job claims will pause while files are copied.",
    )
  )
    return;
  act(async () => {
    backupNotice.value = "";
    const result = await api<{ id: string }>(
      id ? "backups/" + id + "/restore" : "backups",
      "POST",
    );
    backupNotice.value = id
      ? "Restored to recoveries/" + result.id + ". Live data is unchanged."
      : "Verified backup created in backups/" + result.id;
    await refresh();
  });
}
const fault = computed(
  () =>
    backupError.value ||
    setup.error.value ||
    statsError.value ||
    flowError.value ||
    procError.value ||
    jobError.value ||
    detailError.value ||
    versionError.value ||
    entryError.value,
);
const current = computed(() => flows.value?.find((w) => w.id === id.value));
const name = (key: string) =>
  flows.value?.find((w) => w.id === key)?.name || key;
const time = (n: number | string) =>
  new Date(Number(n) * 1000).toLocaleString();
function size(n: number | string) {
  let i = 0,
    v = Number(n);
  while (v >= 1024 && i < 4) {
    i++;
    v /= 1024;
  }
  return v.toFixed(i ? 1 : 0) + " " + ["B", "KiB", "MiB", "GiB", "TiB"][i];
}
const matches = (item: unknown) =>
  JSON.stringify(item).toLowerCase().includes(search.value.toLowerCase());
const filtered = computed(() =>
  jobs.value
    ?.filter(
      (j) =>
        (page.value !== "quarantine" || j.status === "quarantined") &&
        (!status.value || status.value === j.status) &&
        matches([j, name(j.workflow)]),
    )
    .slice(0, page.value === "overview" ? 8 : 50),
);
const destinations = computed(() =>
  flows.value?.flatMap((w) =>
    w.draft.nodes
      .filter((n) => n.kind === "deliver")
      .map((n) => ({
        workflow: w.name,
        folder: n.config.folder,
        filename: n.config.filename || "{name}",
        overwrite: n.config.overwrite || false,
      })),
  ),
);
function saved(key: string, published: boolean) {
  refresh();
  router.push(published ? "/workflows" : "/designer/" + key);
}
function duplicate(w: Workflow) {
  act(async () => {
    const r = await api<{ id: string }>("workflows", "POST", {
      ...w.draft,
      name: w.name + " copy",
      source: null,
    });
    saved(r.id, false);
  });
}
function change(path: string) {
  if (
    path.endsWith("retry") &&
    !confirm(
      "Run the entire workflow again? Check previous deliveries and external actions first. They may be repeated.",
    )
  )
    return;
  if (path.endsWith("cancel") && !confirm("Cancel this job?")) return;
  act(async () => {
    await api(path, "POST");
    await refresh();
  });
}
function run(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file) return;
  act(async () => {
    const r = await api<{ id: string }>(
      "workflows/" +
        upload.value +
        "/run?name=" +
        encodeURIComponent(file.name),
      "POST",
      file,
    );
    router.push("/jobs/" + r.id);
    await refresh();
  });
}
function download(row: Entry) {
  act(async () =>
    save(
      await api<Blob>("artifacts/" + row.id, "GET", undefined, true),
      String(row.name),
    ),
  );
}
function storeCredential(event: Event) {
  const form = event.target as HTMLFormElement;
  const fields = new FormData(form);
  const name = String(fields.get("name"));
  if (
    entries.value?.some((row) => row.name === name && row.configured) &&
    !confirm("Replace bearer token for " + name + "?")
  )
    return;
  form.reset();
  act(async () => {
    await api("credentials", "POST", { name, secret: fields.get("secret") });
    await refresh();
  });
}
function clearAccount() {
  editing.value = null;
  enabledAccount.value = true;
  newUser.value = newPass.value = "";
  newRole.value = "viewer";
}
function editAccount(row: Entry) {
  clearAccount();
  editing.value = Number(row.revision);
  enabledAccount.value = !!Number(row.enabled);
  newUser.value = String(row.username);
  newRole.value = String(row.role);
  nextTick(() => document.getElementById("account-role")?.focus());
}
function register() {
  const update = editing.value !== null;
  if (
    update &&
    !confirm("Change access and revoke all sessions for " + newUser.value + "?")
  )
    return;
  act(async () => {
    await api(update ? "users/access" : "users", "POST", {
      ...(update
        ? { revision: editing.value, enabled: enabledAccount.value }
        : {}),
      username: newUser.value,
      password: newPass.value || undefined,
      role: newRole.value,
    });
    clearAccount();
    await refresh();
  });
}
</script>
<template>
  <div role="alert" v-if="error || fault" class="alert row">
    {{ error || fault
    }}<button
      title="Dismiss or retry"
      @click="
        error = '';
        refresh();
      "
    >
      <X />
    </button>
  </div>
  <main v-if="!token" class="login">
    <div class="hero">
      <div class="brand"><ChevronsRight />Relay</div>
      <div class="route"><Inbox /><FileSearch /><FolderOutput /></div>
      <div>
        <div class="eyebrow">File automation</div>
        <h2>Watch. Process.<br />Deliver.</h2>
      </div>
    </div>
    <form @submit.prevent="login">
      <template v-if="setup.data.value">
        <h1>
          {{ setup.data.value.required ? "Set up Relay" : "Welcome back" }}
        </h1>
        <p>
          {{
            setup.data.value.required
              ? "Create the first administrator for this installation."
              : "Sign in to your Relay workspace."
          }}
        </p>
        <label
          >Username<input required autocomplete="username" v-model="username"
        /></label>
        <label
          >Password<input
            type="password"
            required
            :minlength="setup.data.value.required ? 12 : 1"
            :autocomplete="
              setup.data.value.required ? 'new-password' : 'current-password'
            "
            v-model="password"
        /></label>
        <p v-if="setup.data.value.required">Use at least 12 characters.</p>
        <button class="primary" :disabled="busy">
          {{ setup.data.value.required ? "Create administrator" : "Sign in"
          }}<ArrowRight />
        </button>
      </template>
      <p v-else>Connecting to Relay…</p>
    </form>
  </main>
  <div class="shell" v-else>
    <aside :class="{ open }">
      <div class="brand"><ChevronsRight />Relay</div>
      <nav>
        <template v-for="([path, label, icon], i) of nav" :key="path">
          <div class="eyebrow" v-if="[0, 3, 8].includes(i)">
            {{
              i === 0 ? "Workspace" : i === 3 ? "Resources" : "Administration"
            }}
          </div>
          <RouterLink
            v-if="
              admin ||
              ![
                'users',
                'credentials',
                'backups',
                'audit',
                'workflows',
                'artifacts',
                'destinations',
              ].includes(path)
            "
            :to="'/' + path"
            :class="{
              active:
                page === path ||
                (path === 'workflows' &&
                  ['designer', 'versions'].includes(page)),
            }"
            @click="open = false"
            ><component :is="icon" />{{ label }}</RouterLink
          >
        </template>
      </nav>
      <div class="account row">
        <span
          >{{ username }}<small>{{ role }}</small></span
        ><button title="Sign out" @click="logout"><LogOut /></button>
      </div>
    </aside>
    <div class="workspace">
      <header class="row">
        <button class="mobile" title="Toggle navigation" @click="open = !open">
          <Menu /></button
        ><span>Relay</span> / <strong>{{ title }}</strong>
        <span class="spacer" /><span
          class="badge completed"
          v-if="stats && !statsError"
          >Connected</span
        ><button title="Refresh" @click="refresh"><RefreshCw /></button
        ><button title="Toggle theme" @click="dark = !dark">
          <Sun v-if="dark" /><Moon v-else />
        </button>
      </header>
      <main class="content">
        <div class="row wrap heading">
          <h1 tabindex="-1">{{ title }}</h1>
          <span class="spacer" />
          <RouterLink
            v-if="admin && ['workflows', 'overview'].includes(page)"
            class="button primary"
            to="/designer"
            ><Plus />New workflow</RouterLink
          >
          <input
            v-if="
              ['workflows', 'artifacts', 'processors', 'jobs'].includes(page) &&
              !id
            "
            class="search"
            v-model="search"
            placeholder="Search this page…"
            aria-label="Search"
          />
          <select
            v-if="page === 'jobs' && !id"
            v-model="status"
            aria-label="Filter by status"
          >
            <option value="">All statuses</option>
            <option v-for="(_, s) in stats?.counts" :key="s">{{ s }}</option>
          </select>
        </div>
        <template v-if="stats && flows">
          <div
            v-if="['overview', 'stats'].includes(page)"
            class="metrics panel"
          >
            <div
              v-for="[label, value, icon] in [
                ['Workflows', stats.workflows, Branch],
                ['Running', stats.counts.running || 0, Activity],
                ['Queued', stats.counts.queued || 0, Logs],
                ['Quarantined', stats.counts.quarantined || 0, ShieldAlert],
              ]"
              :key="String(label)"
            >
              <span class="row"><component :is="icon" />{{ label }}</span
              ><strong>{{ value }}</strong>
            </div>
          </div>
          <div
            v-if="page === 'stats' || page === 'overview'"
            class="panel row wrap storage"
          >
            <HardDrive /><b>Artifact storage</b
            ><span>{{ size(stats.bytes) }} stored</span
            ><span class="spacer" />{{ size(stats.free) }} free
          </div>
          <div class="panel" v-if="page === 'stats'">
            <h2>Job counts</h2>
            <table>
              <tbody>
                <tr v-for="(n, key) in stats.counts" :key="key">
                  <td>{{ key }}</td>
                  <td>{{ n }}</td>
                </tr>
              </tbody>
            </table>
            <p v-if="!stats.jobs">No jobs yet.</p>
          </div>
          <div
            v-if="page === 'overview' && admin && !flows.length"
            class="panel empty"
          >
            <Branch />
            <h2>Start your first workflow</h2>
            <p>
              Connect an inbox to a series of processors and choose where files
              should go.
            </p>
            <RouterLink v-if="admin" to="/designer" class="button primary"
              >Open designer <ArrowRight
            /></RouterLink>
          </div>
          <div
            v-if="
              filtered &&
              ['overview', 'jobs', 'quarantine'].includes(page) &&
              !id
            "
            class="panel"
          >
            <h2 class="row" v-if="page === 'overview'">
              Recent jobs<span class="spacer" /><RouterLink
                class="row"
                to="/jobs"
                >View all <ArrowRight
              /></RouterLink>
            </h2>
            <table v-if="filtered.length" class="jobs-list">
              <thead>
                <tr>
                  <th>Job</th>
                  <th>Workflow</th>
                  <th>Status</th>
                  <th>Attempt</th>
                  <th>Created</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="j in filtered" :key="j.id">
                  <td>
                    <RouterLink :to="'/jobs/' + j.id">{{
                      j.id.slice(0, 8)
                    }}</RouterLink>
                  </td>
                  <td>{{ name(j.workflow) }} · v{{ j.version }}</td>
                  <td>
                    <span class="badge" :class="j.status">{{ j.status }}</span>
                  </td>
                  <td>{{ j.attempt }}</td>
                  <td>{{ time(j.created) }}</td>
                </tr>
              </tbody>
            </table>
            <p class="empty" v-else>No matching jobs on this page.</p>
          </div>
          <template v-else-if="page === 'jobs' && job">
            <div class="panel">
              <h2 class="row wrap">
                {{ name(job.workflow) }} · v{{ job.version }}
                <span class="badge" :class="job.status">{{
                  job.status
                }}</span><span class="spacer" />
                <button
                  v-if="
                    admin &&
                    ['running', 'queued', 'retry_scheduled'].includes(
                      job.status,
                    )
                  "
                  @click="change('jobs/' + id + '/cancel')"
                >
                  Cancel
                </button>
                <button
                  v-if="
                    admin &&
                    [
                      'failed',
                      'quarantined',
                      'cancelled',
                      'recovery_required',
                    ].includes(job.status)
                  "
                  @click="change('jobs/' + id + '/retry')"
                >
                  Retry
                </button>
              </h2>
              <p>Job {{ id }} · Attempt {{ job.attempt }}</p>
              <p>Artifact {{ job.artifact }}</p>
              <p v-if="job.error">{{ job.error }}</p>
            </div>
            <section class="panel" v-if="admin && job.outputs.length">
              <h2>Derived files</h2>
              <article
                v-for="out in job.outputs"
                :key="String(out.id) + out.parent"
              >
                <p>
                  Attempt {{ out.attempt }} · {{ out.node }} · {{ out.name }} ·
                  {{ size(String(out.size)) }}
                </p>
                <p>Parent {{ out.parent }} → {{ out.id }}</p>
                <p style="overflow-wrap: anywhere">BLAKE3 {{ out.checksum }}</p>
                <span v-if="out.expired">Expired</span>
                <button v-else @click="download(out)">
                  <Download />Download {{ out.name }}
                </button>
              </article>
            </section>
            <RunGraph
              v-if="admin"
              :key="job.id"
              :workflow="job.workflow"
              :version="job.version"
              :attempt="job.attempt"
              :steps="job.steps"
            />
            <div class="panel">
              <h2>Execution timeline</h2>
              <table>
                <tbody>
                  <tr v-for="(event, i) in job.events" :key="i">
                    <td>{{ time(event.created) }}</td>
                    <td>
                      <span class="badge" :class="String(event.status)">{{
                        event.status
                      }}</span>
                    </td>
                  </tr>
                </tbody>
              </table>
            </div>
            <div class="panel">
              <h2>Step logs</h2>
              <table>
                <thead>
                  <tr>
                    <th>Attempt</th>
                    <th>Node</th>
                    <th>Status</th>
                    <th>Detail</th>
                  </tr>
                </thead>
                <tbody>
                  <tr v-for="(s, i) in job.steps" :key="i">
                    <td>{{ s.attempt }}</td>
                    <td>{{ s.node }}</td>
                    <td>{{ s.status }}</td>
                    <td>{{ s.detail }}</td>
                  </tr>
                </tbody>
              </table>
            </div>
          </template>
          <template v-if="page === 'workflows'">
            <input type="file" ref="file" hidden @change="run" />
            <div class="panel">
              <table v-if="flows.some(matches)">
                <thead>
                  <tr>
                    <th>Workflow</th>
                    <th>Published</th>
                    <th>Draft source</th>
                    <th>Actions</th>
                  </tr>
                </thead>
                <tbody>
                  <tr v-for="w in flows.filter(matches)" :key="w.id">
                    <td>
                      <RouterLink v-if="admin" :to="'/designer/' + w.id">{{
                        w.name
                      }}</RouterLink><b v-else>{{ w.name }}</b
                      ><small>{{ w.draft.nodes.length }} steps in draft</small>
                    </td>
                    <td>
                      {{ w.published ? "v" + w.published : "Draft" }}
                      {{ w.paused ? "· Paused" : "" }}
                    </td>
                    <td>{{ w.draft.source || "Manual" }}</td>
                    <td>
                      <div class="row">
                        <RouterLink
                          class="button"
                          :to="'/versions/' + w.id"
                          title="Versions"
                          ><History /></RouterLink
                        ><template v-if="admin"
                          ><button title="Duplicate" @click="duplicate(w)">
                            <Copy /></button
                          ><template v-if="w.published"
                            ><button
                              @click="change('workflows/' + w.id + '/pause')"
                              :title="w.paused ? 'Resume' : 'Pause'"
                            >
                              <Play v-if="w.paused" /><Pause v-else /></button
                            ><button
                              v-if="!w.paused"
                              @click="
                                upload = w.id;
                                ($refs.file as HTMLInputElement).click();
                              "
                            >
                              <Play />Run
                            </button></template
                          ></template
                        >
                      </div>
                    </td>
                  </tr>
                </tbody>
              </table>
              <p class="empty" v-else>
                No workflows found. Create one or import a definition in the
                designer.
              </p>
            </div>
          </template>
          <template v-if="page === 'designer'"
            ><p v-if="!admin">Administrator access required.</p>
            <p v-else-if="id && !current">Workflow unavailable.</p>
            <Designer
              v-else-if="processors"
              :key="id"
              :id="id"
              :processors="processors"
              :initial="current?.draft"
              @saved="saved"
          /></template>
          <template v-if="page === 'versions'"
            ><h2>{{ current?.name }}</h2>
            <details class="panel" v-for="v in versions" :key="v.version">
              <summary>Version {{ v.version }}</summary>
              <button
                @click="
                  save(
                    new FileBlob([JSON.stringify(v.definition, null, 2)]),
                    'workflow.json',
                  )
                "
              >
                <Download /> JSON
              </button>
              <pre>{{ JSON.stringify(v.definition, null, 2) }}</pre>
            </details>
            <p v-if="!versions?.length">No published versions.</p></template
          >
          <div class="catalog" v-if="page === 'processors'">
            <article
              v-for="p in processors?.filter(matches)"
              :key="p.id"
              class="panel"
            >
              <small>{{ p.category }}</small>
              <h3>{{ p.name }}</h3>
              <p>{{ p.description }}</p>
              <details>
                <summary>Configuration schema</summary>
                <pre>{{ p.schema }}</pre>
              </details>
            </article>
          </div>
          <form
            class="panel row wrap storage"
            @submit.prevent="register"
            v-if="admin && page === 'users'"
          >
            <label
              >Username<input
                required
                :readonly="editing !== null"
                v-model="newUser" /></label
            ><label
              >{{ editing === null ? "Password" : "New password (optional)"
              }}<input
                autocomplete="new-password"
                :required="editing === null"
                minlength="12"
                type="password"
                v-model="newPass" /></label
            ><label
              >Role<select id="account-role" v-model="newRole">
                <option>admin</option>
                <option>viewer</option>
              </select></label
            ><label v-if="editing !== null"
              >Access<select v-model="enabledAccount">
                <option :value="true">Enabled</option>
                <option :value="false">Disabled</option>
              </select></label
            >
            <button :disabled="busy">
              {{ editing === null ? "Add user" : "Save access" }}
            </button>
            <button v-if="editing !== null" type="button" @click="clearAccount">
              Cancel
            </button>
          </form>
          <template v-if="admin && page === 'credentials'">
            <p>
              HTTPS destinations use bearer tokens. Set RELAY_ENDPOINTS and
              RELAY_KEY_FILE on the server to enable encrypted storage.
            </p>
            <form
              v-if="entries?.length"
              class="panel row wrap storage"
              @submit.prevent="storeCredential"
            >
              <label
                >Endpoint<select name="name" required>
                  <option v-for="row in entries" :key="row.name">
                    {{ row.name }}
                  </option>
                </select></label
              ><label
                >New bearer token<input
                  type="password"
                  name="secret"
                  autocomplete="off"
                  required /></label
              ><button :disabled="busy">Save credential</button>
            </form></template
          >
          <p v-if="page === 'destinations'">
            Local output folders configured in workflow drafts
          </p>
          <div class="panel" v-if="page === 'destinations' || entries">
            <table
              v-if="(page === 'destinations' ? destinations : entries)?.length"
            >
              <thead>
                <tr>
                  <th
                    v-for="(_, key) in (page === 'destinations'
                      ? destinations
                      : entries)?.[0]"
                    :key="key"
                  >
                    {{ key }}
                  </th>
                  <th v-if="page === 'users'">Access</th>
                  <th v-if="page === 'artifacts'">File</th>
                </tr>
              </thead>
              <tbody>
                <tr
                  v-for="(row, i) in (page === 'destinations'
                    ? destinations
                    : entries
                  )?.filter(matches)"
                  :key="i"
                >
                  <td v-for="(v, key) in row" :key="key" :title="String(v)">
                    {{
                      ["created", "updated"].includes(String(key))
                        ? time(String(v))
                        : key === "size"
                          ? size(String(v))
                          : key === "workflow" && page === "sources"
                            ? name(String(v))
                            : key === "enabled" && page === "users"
                              ? Number(v)
                                ? "Yes"
                                : "No"
                              : v
                    }}
                  </td>
                  <td v-if="page === 'users'">
                    <span v-if="(row as Entry).username === username"
                      >Your account</span
                    ><button
                      v-else
                      :disabled="busy"
                      @click="editAccount(row as Entry)"
                    >
                      Edit access
                    </button>
                  </td>
                  <td v-if="page === 'artifacts'">
                    <button
                      @click="download(row as Entry)"
                      title="Download artifact"
                    >
                      <Download />
                    </button>
                  </td>
                </tr>
              </tbody>
            </table>
            <p class="empty" v-else>No records on this page.</p>
          </div>
          <div class="row" v-if="paged">
            <button :disabled="!offset" @click="offset -= 50">Previous</button
            >Page {{ offset / 50 + 1
            }}<button
              :disabled="(jobs || entries || []).length < 50"
              @click="offset += 50"
            >
              Next
            </button>
          </div>
          <template v-if="page === 'backups' && admin">
            <section class="panel storage">
              <h2 class="row wrap">
                Local snapshots <span class="spacer" /><button
                  class="primary"
                  :disabled="busy"
                  @click="snapshot()"
                >
                  <DatabaseBackup />Create backup
                </button>
              </h2>
              <p>
                Wait for active jobs and uploads to finish. A snapshot contains
                the database, managed artifacts, encrypted credentials and
                receipts. Keep a separate copy of the master key, environment
                and profiles.
              </p>
              <p>
                {{ size(stats.free) }} free · {{ size(stats.bytes) }} of managed
                files. Move verified copies off this volume for disaster
                recovery.
              </p>
              <p role="status" v-if="busy || backupNotice">
                {{ busy ? "Maintenance in progress…" : backupNotice }}
              </p>
            </section>
            <div class="panel">
              <table v-if="backups?.length">
                <thead>
                  <tr>
                    <th>Snapshot ID</th>
                    <th>Created</th>
                    <th>Actions</th>
                  </tr>
                </thead>
                <tbody>
                  <tr v-for="copy in backups" :key="copy.id">
                    <td>{{ copy.id }}</td>
                    <td>{{ time(copy.created) }}</td>
                    <td>
                      <button :disabled="busy" @click="snapshot(copy.id)">
                        Restore copy
                      </button>
                    </td>
                  </tr>
                </tbody>
              </table>
              <p class="empty" v-else-if="backups">No local backups yet.</p>
              <p v-else>Loading snapshots…</p>
            </div>
            <p>
              Restore creates a new, inactive data directory. Inspect it offline
              before switching RELAY_DATA. Sessions and webhook tokens must be
              renewed after restore.
            </p>
          </template>
          <div class="panel storage" v-if="page === 'settings'">
            <h3>Appearance</h3>
            <label><input type="checkbox" v-model="dark" /> Dark theme</label>
          </div>
        </template>
        <p v-else>Loading workspace…</p>
      </main>
    </div>
  </div>
</template>
