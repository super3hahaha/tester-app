<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, nextTick, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

// 模块级单例，防止组件重建时产生多个监听
let _claudeLogUnlisten: UnlistenFn | null = null;
import { openUrl } from "@tauri-apps/plugin-opener";

interface SheetSelection {
  spreadsheetId: string;
  spreadsheetName: string;
  tabName: string;
  data: { headers: string[]; rows: string[][]; spreadsheet_url: string };
}

interface SlidesSelection {
  id: string;
  name: string;
  pages: number[];
}

interface KbProduct {
  id: string;
  name: string;
}

interface KbDoc {
  id: string;
  name: string;
  productIds: string[];
}

const props = defineProps<{
  sheetSelection: SheetSelection | null;
  slidesSelection: SlidesSelection[];
  activeOption?: string;
}>();

interface LogEvent {
  text: string;
  kind: string;
  tool?: string;
  duration_ms?: number;
  timestamp: string;
}

function nowHms(): string {
  const d = new Date();
  const pad = (n: number) => n.toString().padStart(2, "0");
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}

function pushLog(text: string, kind = "text", tool?: string, duration_ms?: number) {
  logs.value.push({ text, kind, tool, duration_ms, timestamp: nowHms() });
}

function iconFor(kind: string): string {
  switch (kind) {
    case "tool":
      return "🔧";
    case "tool_done":
      return "✓";
    case "error":
      return "✗";
    case "system":
      return "ℹ";
    case "result":
      return "✓";
    case "user":
      return "›";
    case "info":
      return "·";
    default:
      return " ";
  }
}

function formatLogText(log: LogEvent): string {
  if (log.kind === "tool_done") {
    const dur = log.duration_ms != null ? ` (${(log.duration_ms / 1000).toFixed(1)}s)` : "";
    const trimmed = log.text.trim();
    if (!trimmed) {
      return `${log.tool || "Tool"} completed with no output${dur}`;
    }
    const first = trimmed.split("\n")[0];
    const more = trimmed.includes("\n") ? " …" : "";
    return `${first}${more}${dur}`;
  }
  return log.text;
}

const generating = ref(false);
const progress = ref("");
const logs = ref<LogEvent[]>([]);
const error = ref("");
const done = ref(false);
const hasSession = ref(false);
const userInput = ref("");
const pastedInputImages = ref<string[]>([]);
const extraInfo = ref("");
const sending = ref(false);
const endingSession = ref(false);
const logPanel = ref<HTMLElement | null>(null);
const stopping = ref(false);
const cancelRequested = ref(false);
const claudeStarted = ref(false);

// 用例生成模型来自设置页「模型配置 · 用例生成」，默认 Sonnet。
const selectedModel = ref<string>("claude-sonnet-4-6");

interface ExportInfo {
  path: string;
  name: string;
}
interface UploadResult {
  drive_id: string;
  web_url: string;
  converted: boolean;
}
const latestExport = ref<ExportInfo | null>(null);
const uploading = ref(false);
const uploadResult = ref<UploadResult | null>(null);
const uploadError = ref("");
// Timestamp (ms) when the current task started. Used to filter find_latest_export
// so we only surface xlsx files created/modified during this run — not stale outputs
// from a previous run that didn't get cleaned up.
const generationStartMs = ref<number | null>(null);

// Snapshot of the generation context — captured at handleGenerate time and used
// when writing the manifest after Drive upload. Keeps the link between the
// uploaded sheet (Drive ID) and its source files (CSV + PPTX + page selections).
interface GenContext {
  csvPath: string | null;
  pptxPaths: string[];
  htmlPath: string | null;
  slidePages: { name: string; pages: number[] }[];
  model: string;
}
const lastGenContext = ref<GenContext | null>(null);

async function resolveSkillVersion(): Promise<string> {
  try {
    const ver = await invoke<string | null>("get_skill_local_version", {
      name: "test-case-generator",
    });
    if (ver) {
      return `test-case-generator@${ver}`;
    }
  } catch {}
  return "test-case-generator@unknown";
}

const idleSeconds = ref(0);
const idleActive = ref(false);
const IDLE_THRESHOLD = 3;
let idleTimer: ReturnType<typeof setInterval> | null = null;
let idleStart = 0;

function startIdleWatch() {
  stopIdleWatch();
  idleStart = Date.now();
  idleSeconds.value = 0;
  idleActive.value = true;
  idleTimer = setInterval(() => {
    idleSeconds.value = Math.floor((Date.now() - idleStart) / 1000);
  }, 1000);
}

function stopIdleWatch() {
  if (idleTimer) {
    clearInterval(idleTimer);
    idleTimer = null;
  }
  idleActive.value = false;
  idleSeconds.value = 0;
}

const showIdle = computed(
  () => generating.value && idleActive.value && idleSeconds.value >= IDLE_THRESHOLD
);

onMounted(async () => {
  _claudeLogUnlisten?.();
  _claudeLogUnlisten = await listen<{ text: string; kind: string; tool?: string; duration_ms?: number; done: boolean }>(
    "claude-log",
    (event) => {
      const { text, kind, tool, duration_ms, done: isDone } = event.payload;
      pushLog(text, kind, tool, duration_ms);
      if (isDone) {
        done.value = true;
        generating.value = false;
        sending.value = false;
        progress.value = "Done!";
        stopIdleWatch();
        checkSession();
        refreshLatestExport();
      } else {
        startIdleWatch();
      }
      nextTick(() => {
        if (logPanel.value) {
          logPanel.value.scrollTop = logPanel.value.scrollHeight;
        }
      });
    }
  );

  checkSession();
});

onUnmounted(() => {
  stopIdleWatch();
  // 不在 unmount 时取消监听——组件销毁后后台任务仍可能在跑，
  // 重建时 onMounted 会先清掉旧监听再注册新的
});

async function checkSession() {
  try {
    const [running, session] = await invoke<[boolean, boolean]>("get_claude_status");
    generating.value = running;
    hasSession.value = session;
  } catch {}
}

async function refreshLatestExport() {
  try {
    latestExport.value = await invoke<ExportInfo | null>("find_latest_export", {
      sinceMs: generationStartMs.value,
    });
  } catch {
    latestExport.value = null;
  }
}

async function handleUploadToDrive() {
  if (!latestExport.value || uploading.value) return;
  uploading.value = true;
  uploadError.value = "";
  uploadResult.value = null;
  try {
    uploadResult.value = await invoke<UploadResult>("upload_xlsx_to_drive", {
      filePath: latestExport.value.path,
      convertToSheets: true,
      folderName: "tester-app",
    });
    // Write manifest linking the uploaded Drive sheet back to its source files,
    // so the feedback flow in ComparePage can pull source CSV/PPTX into the zip.
    // Silent on failure — manifest is non-critical; compare-feedback degrades to "no sources".
    if (uploadResult.value && lastGenContext.value) {
      try {
        const skillVersion = await resolveSkillVersion();
        await invoke("write_generate_manifest", {
          driveId: uploadResult.value.drive_id,
          webUrl: uploadResult.value.web_url,
          sourceCsvPath: lastGenContext.value.csvPath,
          pptxPaths: lastGenContext.value.pptxPaths,
          htmlPath: lastGenContext.value.htmlPath,
          slidePages: lastGenContext.value.slidePages,
          model: lastGenContext.value.model,
          skillVersion,
        });
      } catch (e) {
        console.warn("write_generate_manifest failed:", e);
      }
    }
  } catch (e: any) {
    uploadError.value = String(e);
  } finally {
    uploading.value = false;
  }
}

// ── 本地需求文档（HTML / 图片）────────────────────────────────────────────────
// 与 Google Slides 并列、可共存。HTML 走提取脚本；图片直接复用 Slides 导出后
// 的图片管线交给模型读取，不能把图片塞进 htmlPath，否则后端会误跑 HTML 提取。
const htmlPath = ref<string | null>(null);
const requirementImagePaths = ref<string[]>([]);

function localFileName(path: string): string {
  return path.split(/[/\\]/).pop() || path;
}

const requirementFileSummary = computed(() => {
  const parts: string[] = [];
  if (htmlPath.value) parts.push(localFileName(htmlPath.value));
  if (requirementImagePaths.value.length === 1) {
    parts.push(localFileName(requirementImagePaths.value[0]));
  } else if (requirementImagePaths.value.length > 1) {
    parts.push(`${requirementImagePaths.value.length} images`);
  }
  return parts.join(" · ");
});

const requirementFileTitle = computed(() =>
  [htmlPath.value, ...requirementImagePaths.value].filter(Boolean).join("\n")
);

async function pickRequirementFiles() {
  try {
    const selected = await open({
      multiple: true,
      filters: [
        {
          name: "需求文档（HTML / 图片）",
          extensions: ["html", "htm", "png", "jpg", "jpeg", "webp", "gif"],
        },
      ],
    });
    if (!selected) return;
    const paths = Array.isArray(selected) ? selected : [selected];
    const htmlFiles = paths.filter((path) => /\.html?$/i.test(path));
    if (htmlFiles.length > 1) {
      error.value = "一次生成仅支持导入 1 个 HTML 需求文档；图片可以多选。";
      return;
    }
    htmlPath.value = htmlFiles[0] ?? null;
    requirementImagePaths.value = paths.filter((path) =>
      /\.(?:png|jpe?g|webp|gif)$/i.test(path)
    );
    error.value = "";
  } catch (e: any) {
    error.value = String(e);
  }
}

function clearRequirementFiles() {
  htmlPath.value = null;
  requirementImagePaths.value = [];
}

const canGenerate = computed(
  () =>
    props.slidesSelection.length > 0 ||
    !!htmlPath.value ||
    requirementImagePaths.value.length > 0
);

const canSendInput = computed(
  () =>
    hasSession.value &&
    !generating.value &&
    !sending.value &&
    (userInput.value.trim().length > 0 || pastedInputImages.value.length > 0)
);

// 粘贴截图：从剪贴板取图片 → base64 → 后端落盘拿路径（复用知识库那套逻辑）
async function onInputPaste(e: ClipboardEvent) {
  const items = e.clipboardData?.items;
  if (!items) return;
  for (const item of items) {
    if (item.type.startsWith("image/")) {
      e.preventDefault();
      const file = item.getAsFile();
      if (!file) continue;
      try {
        const buf = await file.arrayBuffer();
        let binary = "";
        const bytes = new Uint8Array(buf);
        for (let i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]);
        const b64 = btoa(binary);
        const ext = item.type.split("/")[1] || "png";
        const path = await invoke<string>("kb_save_temp_image", {
          dataBase64: b64,
          ext,
        });
        pastedInputImages.value.push(path);
      } catch (err) {
        error.value = String(err);
      }
    }
  }
}

function removePastedInputImage(idx: number) {
  pastedInputImages.value.splice(idx, 1);
}

function pastedImageName(path: string): string {
  return path.split(/[/\\]/).pop() || path;
}

async function handleGenerate() {
  if (!canGenerate.value) return;

  generating.value = true;
  cancelRequested.value = false;
  claudeStarted.value = false;
  error.value = "";
  done.value = false;
  hasSession.value = false;
  logs.value = [];
  latestExport.value = null;
  uploadResult.value = null;
  uploadError.value = "";
  generationStartMs.value = Date.now();
  startIdleWatch();

  try {
    let csvPath: string | null = null;
    if (props.sheetSelection) {
      progress.value = "Exporting Sheet as CSV...";
      pushLog(
        `[1/3] Exporting "${props.sheetSelection.spreadsheetName}" > "${props.sheetSelection.tabName}" as CSV`,
        "info"
      );

      csvPath = await invoke<string>("export_sheet_csv", {
        spreadsheetId: props.sheetSelection.spreadsheetId,
        range: props.sheetSelection.tabName,
      });
      pushLog(`  -> ${csvPath}`);
      if (cancelRequested.value) throw new Error("__cancelled__");
    } else {
      pushLog("[1/3] No Sheet selected — generating from requirements only", "info");
    }

    // 本地导入图片与 Slides 导出图片走同一条后续链路。
    const imgPaths: string[] = [...requirementImagePaths.value];
    if (requirementImagePaths.value.length > 0) {
      pushLog(`[2/3] Using ${requirementImagePaths.value.length} imported image(s)`, "info");
      requirementImagePaths.value.forEach((p) => pushLog(`  -> ${p}`));
    }
    for (let i = 0; i < props.slidesSelection.length; i++) {
      if (cancelRequested.value) throw new Error("__cancelled__");
      const slide = props.slidesSelection[i];
      progress.value = `Exporting slides ${i + 1}/${props.slidesSelection.length}...`;
      pushLog(`[2/3] Exporting "${slide.name}" pages ${slide.pages.join(",")} as images`, "info");

      const paths = await invoke<string[]>("export_slides_pdf", {
        presentationId: slide.id,
        name: slide.name,
        pages: slide.pages,
      });
      imgPaths.push(...paths);
      paths.forEach((p) => pushLog(`  -> ${p}`));
    }

    if (cancelRequested.value) throw new Error("__cancelled__");
    claudeStarted.value = true;
    progress.value = "正在生成测试用例…";
    pushLog("[3/3] 使用全局 AI 引擎执行 test-case-generator skill", "info");
    if (csvPath) pushLog(`  CSV: ${csvPath}`);
    pushLog(`  Images: ${imgPaths.length} page(s)`);
    if (htmlPath.value) {
      pushLog(`  HTML: ${htmlPath.value}`);
      pushLog("  (skill 会先提取正文与原型图，并询问这次要分析哪几个章节)", "info");
    }

    lastGenContext.value = {
      csvPath,
      pptxPaths: imgPaths,
      htmlPath: htmlPath.value,
      slidePages: [],
      model: selectedModel.value,
    };

    const extra = extraInfo.value.trim();
    extraInfo.value = "";

    let preferencePaths: string[] = [];
    if (selectedDocIds.value.length > 0) {
      preferencePaths = await invoke<string[]>("kb_resolve_doc_paths", {
        ids: [...selectedDocIds.value],
      });
    }

    await invoke("run_claude_task", {
      csvPath,
      pptxPaths: imgPaths,
      htmlPath: htmlPath.value,
      model: selectedModel.value,
      extraInfo: extra || null,
      preferencePaths,
    });
  } catch (e: any) {
    if (String(e).includes("__cancelled__")) {
      pushLog("Stopped.", "info");
    } else {
      error.value = String(e);
    }
    progress.value = "";
    generating.value = false;
    stopping.value = false;
    cancelRequested.value = false;
    claudeStarted.value = false;
  }
}

async function handleSendInput() {
  if (!canSendInput.value) return;

  const text = userInput.value.trim();
  const images = pastedInputImages.value.slice();
  userInput.value = "";
  pastedInputImages.value = [];
  sending.value = true;
  generating.value = true;
  done.value = false;
  error.value = "";
  progress.value = "正在发送给 AI…";

  let input = text;
  if (images.length > 0) {
    const imageLines = images.map((p) => `Image: ${p}`).join("\n");
    input = text ? `${imageLines}\n\n${text}` : imageLines;
  }

  pushLog(`> ${text}${images.length > 0 ? ` [+${images.length} image(s)]` : ""}`, "user");
  startIdleWatch();

  try {
    await invoke("send_claude_input", { input, model: selectedModel.value, imagePaths: images });
  } catch (e: any) {
    error.value = String(e);
    sending.value = false;
    generating.value = false;
    progress.value = "";
  }
}

async function handleEndSession() {
  if (!hasSession.value || generating.value || endingSession.value) return;

  endingSession.value = true;
  error.value = "";
  try {
    await invoke("end_claude_session");
    hasSession.value = false;
    userInput.value = "";
    pastedInputImages.value = [];
    pushLog("会话已结束。", "info");
  } catch (e: any) {
    error.value = String(e);
  } finally {
    endingSession.value = false;
  }
}

function handleInputKeydown(e: KeyboardEvent) {
  if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
    e.preventDefault();
    handleSendInput();
  }
}

async function handleStop() {
  if (!generating.value || stopping.value) return;
  stopping.value = true;
  cancelRequested.value = true;
  if (claudeStarted.value) {
    try {
      await invoke("stop_claude");
      pushLog("已请求停止 AI 任务…", "info");
    } catch (e: any) {
      error.value = String(e);
      stopping.value = false;
    }
  }
  // if not yet at Claude stage, cancelRequested flag will abort the export loop
}

// ── 偏好文件区 ────────────────────────────────────────────────────────────────

const kbProducts = ref<KbProduct[]>([]);
const kbDocs = ref<KbDoc[]>([]);
const selectedDocIds = ref<string[]>([]);
const showKbModal = ref(false);

async function loadKbData() {
  try {
    const [prods, docs] = await Promise.all([
      invoke<KbProduct[]>("kb_list_products"),
      invoke<KbDoc[]>("kb_list_docs"),
    ]);
    kbProducts.value = prods;
    kbDocs.value = docs;
    // 清理已被删除的资料的勾选
    const liveIds = new Set(docs.map((d) => d.id));
    selectedDocIds.value = selectedDocIds.value.filter((id) => liveIds.has(id));
  } catch {}
}

interface KbGroup {
  key: string;
  label: string;
  docs: KbDoc[];
}

// 按产品分组：通用组 + 各产品组（一份资料关联多产品时在多组出现）
const kbGroups = computed<KbGroup[]>(() => {
  const groups: KbGroup[] = [];
  const commonDocs = kbDocs.value.filter((d) => d.productIds.length === 0);
  if (commonDocs.length > 0) groups.push({ key: "common", label: "通用", docs: commonDocs });
  for (const p of kbProducts.value) {
    const docs = kbDocs.value.filter((d) => d.productIds.includes(p.id));
    if (docs.length > 0) groups.push({ key: p.id, label: p.name, docs });
  }
  return groups;
});

const hasKbDocs = computed(() => kbDocs.value.length > 0);

// 已勾选资料（去重，按 docId）——用于概览 chip
const selectedDocs = computed(() =>
  kbDocs.value.filter((d) => selectedDocIds.value.includes(d.id))
);

function removeDoc(id: string) {
  selectedDocIds.value = selectedDocIds.value.filter((x) => x !== id);
}

// 组全选状态（按 docId 判断；同一资料在多组联动）
function groupAllChecked(group: KbGroup): boolean {
  return group.docs.length > 0 && group.docs.every((d) => selectedDocIds.value.includes(d.id));
}
function groupSomeChecked(group: KbGroup): boolean {
  return group.docs.some((d) => selectedDocIds.value.includes(d.id));
}
function toggleGroup(group: KbGroup) {
  if (groupAllChecked(group)) {
    const remove = new Set(group.docs.map((d) => d.id));
    selectedDocIds.value = selectedDocIds.value.filter((id) => !remove.has(id));
  } else {
    const add = group.docs.map((d) => d.id).filter((id) => !selectedDocIds.value.includes(id));
    selectedDocIds.value = [...selectedDocIds.value, ...add];
  }
}

async function loadGenModel() {
  try {
    const cfg = await invoke<{ testcase?: string }>("get_model_config");
    if (cfg?.testcase) selectedModel.value = cfg.testcase;
  } catch {}
}

onMounted(() => {
  loadKbData();
  loadGenModel();
});

watch(
  () => props.activeOption,
  (v) => {
    if (v === "generate") {
      loadKbData();
      loadGenModel();
    }
  }
);
</script>

<template>
  <div class="generate-page">
    <!-- Top bar: selections + action in one row -->
    <div class="top-bar">
      <div class="sel-card" :class="{ empty: !sheetSelection }">
        <span class="sel-title">Google Sheet</span>
        <span v-if="sheetSelection" class="sel-meta">
          {{ sheetSelection.spreadsheetName }} · {{ sheetSelection.tabName }} · {{ sheetSelection.data.rows.length }} rows · {{ sheetSelection.data.headers.length }} columns
        </span>
        <span v-else class="sel-empty">No sheet selected (optional)</span>
      </div>

      <div class="sel-card slides-card" :class="{ empty: slidesSelection.length === 0 }">
        <span class="sel-title">Google Slides</span>
        <span v-if="slidesSelection.length > 0" class="sel-meta">
          <span v-for="s in slidesSelection" :key="s.id">{{ s.name }} · pages {{ s.pages.join(", ") }}</span>
        </span>
        <span v-else class="sel-empty">No slides selected</span>
      </div>

      <div
        class="sel-card html-card"
        :class="{ empty: !htmlPath && requirementImagePaths.length === 0 }"
      >
        <span class="sel-title">HTML / Images</span>
        <span
          v-if="htmlPath || requirementImagePaths.length > 0"
          class="sel-meta html-meta"
          :title="requirementFileTitle"
        >{{ requirementFileSummary }}</span>
        <span v-else class="sel-empty">No local file selected</span>
        <div class="html-actions">
          <button class="html-btn" :disabled="generating" @click="pickRequirementFiles">
            {{ htmlPath || requirementImagePaths.length > 0 ? "Change" : "Import" }}
          </button>
          <button
            v-if="htmlPath || requirementImagePaths.length > 0"
            class="html-btn clear"
            :disabled="generating"
            @click="clearRequirementFiles"
          >
            Clear
          </button>
        </div>
      </div>

      <div class="action-group">
        <button
          v-if="hasKbDocs"
          class="kb-btn"
          :class="{ 'has-sel': selectedDocIds.length > 0 }"
          :disabled="generating"
          @click="showKbModal = true"
        >
          <svg width="15" height="15" viewBox="0 0 16 16" fill="none"><path d="M3 2h7l3 3v9H3V2z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"/><path d="M10 2v3h3" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><path d="M5 7h6M5 10h4" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/></svg>
          知识库
          <span v-if="selectedDocIds.length > 0" class="kb-badge">{{ selectedDocIds.length }}</span>
        </button>
        <button
          class="generate-btn"
          :disabled="!canGenerate || generating"
          @click="handleGenerate"
        >
          {{ generating ? progress : "Generate Test Cases" }}
        </button>
        <button
          v-if="generating"
          class="stop-btn"
          :disabled="stopping"
          @click="handleStop"
        >
          {{ stopping ? "Stopping..." : "■ Stop" }}
        </button>
      </div>
    </div>

    <!-- 已选偏好概览 (only before session starts) -->
    <div v-if="!generating && !hasSession && selectedDocIds.length > 0" class="pref-summary">
      <span class="pref-summary-label">知识库偏好：</span>
      <span
        v-for="doc in selectedDocs"
        :key="doc.id"
        class="pref-chip"
      >
        {{ doc.name }}
        <button class="pref-chip-x" @click="removeDoc(doc.id)">✕</button>
      </span>
    </div>

    <!-- 知识库选择弹窗 -->
    <div v-if="showKbModal" class="modal-overlay" @click.self="showKbModal = false">
      <div class="kb-modal">
        <div class="kb-modal-header">
          <span>选择知识库偏好</span>
          <button class="kb-modal-close" @click="showKbModal = false">✕</button>
        </div>
        <div class="kb-modal-body">
          <p class="kb-modal-hint">勾选要作为约定传给 AI 的资料。勾选产品 = 全选其下资料；同一份资料关联多个产品时状态联动。</p>
          <div v-if="kbGroups.length === 0" class="kb-modal-empty">知识库暂无资料。先到「知识库」页新建。</div>
          <div v-for="group in kbGroups" :key="group.key" class="kb-group">
            <label class="kb-group-head">
              <input
                type="checkbox"
                :checked="groupAllChecked(group)"
                :indeterminate="groupSomeChecked(group) && !groupAllChecked(group)"
                @change="toggleGroup(group)"
              />
              <span class="kb-group-name">{{ group.label }}</span>
              <span class="kb-group-count">{{ group.docs.length }}</span>
            </label>
            <label
              v-for="doc in group.docs"
              :key="`${group.key}-${doc.id}`"
              class="kb-doc"
            >
              <input
                type="checkbox"
                :value="doc.id"
                v-model="selectedDocIds"
              />
              {{ doc.name }}
            </label>
          </div>
        </div>
        <div class="kb-modal-footer">
          <button class="kb-modal-clear" @click="selectedDocIds = []">清空</button>
          <div class="spacer"></div>
          <span class="kb-modal-sel">已选 {{ selectedDocIds.length }} 份</span>
          <button class="kb-modal-done" @click="showKbModal = false">完成</button>
        </div>
      </div>
    </div>

    <!-- Extra info (only before session starts) -->
    <div v-if="!generating && !hasSession" class="extra-info-area">
      <textarea
        v-model="extraInfo"
        class="extra-info-input"
        placeholder="Additional info (optional) — extra context, constraints, or notes"
        rows="2"
      ></textarea>
    </div>

    <!-- Error -->
    <div v-if="error" class="error">{{ error }}</div>

    <!-- Logs -->
    <div v-if="logs.length > 0" class="log-panel">
      <div class="log-header">
        <span>Log</span>
        <span v-if="done && !hasSession" class="log-done">Complete</span>
        <span v-else-if="done && hasSession" class="log-waiting">Waiting for input...</span>
        <span v-else-if="generating" class="log-running">Running...</span>
      </div>
      <div ref="logPanel" class="log-content">
        <div
          v-for="(log, i) in logs"
          :key="i"
          class="log-line"
          :class="`log-${log.kind}`"
        >
          <span class="log-ts">{{ log.timestamp }}</span>
          <span class="log-icon" :class="`icon-${log.kind}`">{{ iconFor(log.kind) }}</span>
          <span v-if="log.tool" class="log-tool">{{ log.tool }}</span>
          <span class="log-text">{{ formatLogText(log) }}</span>
        </div>
        <div v-if="showIdle" class="log-line log-idle">
          <span class="log-icon idle-pulse">⏳</span>
          <span class="log-text">AI 正在处理… ({{ idleSeconds }}s)</span>
        </div>
      </div>

      <!-- Drive upload panel -->
      <div v-if="done && latestExport" class="drive-panel">
        <div class="drive-row">
          <span class="drive-icon">📤</span>
          <span class="drive-file">{{ latestExport.name }}</span>
          <button
            class="drive-btn"
            :disabled="uploading"
            @click="handleUploadToDrive"
          >
            {{ uploading ? "Uploading..." : "Upload to Drive" }}
          </button>
        </div>
        <div v-if="uploadResult" class="drive-success">
          ✅ Uploaded
          <a href="#" @click.prevent="openUrl(uploadResult.web_url)">
            Open in Google Sheets ↗
          </a>
        </div>
        <div v-if="uploadError" class="drive-error">{{ uploadError }}</div>
      </div>

      <!-- Input area for Claude interaction -->
      <div v-if="hasSession && done" class="input-area">
        <div v-if="pastedInputImages.length > 0" class="input-chips">
          <span v-for="(p, i) in pastedInputImages" :key="i" class="input-chip">
            🖼 {{ pastedImageName(p) }}
            <button class="chip-x" @click="removePastedInputImage(i)">✕</button>
          </span>
        </div>
        <div class="input-row">
          <textarea
            v-model="userInput"
            class="claude-input"
            placeholder="输入补充要求… (⌘/Ctrl+Enter 发送，可直接 ⌘/Ctrl+V 粘贴截图)"
            rows="2"
            :disabled="sending"
            @keydown="handleInputKeydown"
            @paste="onInputPaste"
          ></textarea>
          <div class="input-actions">
            <button
              class="end-session-btn"
              :disabled="endingSession"
              @click="handleEndSession"
            >
              {{ endingSession ? "Ending..." : "End" }}
            </button>
            <button
              class="send-btn"
              :disabled="!canSendInput"
              @click="handleSendInput"
            >
              {{ sending ? "Sending..." : "Send" }}
            </button>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.generate-page {
  height: 100%;
  display: flex;
  flex-direction: column;
  padding: 16px 20px;
  box-sizing: border-box;
  overflow: hidden;
}
h3 {
  font-size: 16px;
  margin-bottom: 4px;
}
.top-bar {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 10px;
}
.sel-card {
  flex: 1;
  display: flex;
  align-items: center;
  gap: 8px;
  border: 1px solid #e0e0e0;
  border-radius: 8px;
  padding: 8px 12px;
  background: white;
  min-width: 0;
}
.sel-card.empty {
  border-style: dashed;
  border-color: #ccc;
  background: #fafafa;
}
.sel-title {
  font-size: 13px;
  font-weight: 600;
  white-space: nowrap;
  flex-shrink: 0;
}
.sel-meta {
  font-size: 12px;
  color: #888;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.sel-empty {
  font-size: 12px;
  color: #bbb;
}

/* Slides 只展示名称/页码摘要，不需要和 Sheet 平分剩余宽度；收窄后把空间留给
   本地文件卡片，避免它的空状态文案被挤成两行。 */
.slides-card {
  flex: 0 1 240px;
}

/* HTML 需求文档卡片：比 Sheet/Slides 卡窄，按钮贴右 */
.html-card {
  /* 给标题、单行摘要和 Change/Clear 留出稳定空间。 */
  flex: 0 1 340px;
}
.html-card:not(.empty) {
  border-color: #667eea;
  background: #f7f9ff;
}
.html-meta {
  color: #5a67d8;
  flex: 1;
  min-width: 0;
}
/* 中文文案的行盒比拉丁文高（12px 中文 → 17px，"No sheet selected" 只有 14px），
   不压行高的话这张卡会比旁边的 Sheet / Slides 卡高 2px。锁到 sel-title 的 15px。 */
.html-card .sel-empty,
.html-card .sel-meta {
  line-height: 15px;
  white-space: nowrap;
}
.html-actions {
  display: flex;
  gap: 4px;
  margin-left: auto;
  flex-shrink: 0;
}
.html-btn {
  /* 高度锁死 17px = 卡片内文字的内容高度。按钮一旦比文字高，整张卡就会比旁边的
     Sheet / Slides 卡高出一截（实测不锁时 45px vs 33px）。button 是 border-box，
     这 17px 已含上下 border，靠 inline-flex 让文字垂直居中。
     box-sizing 必须显式写：项目没有全局重置，button 默认 content-box，
     不写的话 border 会再加 2px 出来。 */
  box-sizing: border-box;
  height: 15px;
  padding: 0 9px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-size: 12px;
  /* 显式行高：不写的话 12px 中文的默认行盒是 15px，会被 13px 的内容区裁掉一截 */
  line-height: 13px;
  font-weight: 500;
  color: #4a5568;
  background: white;
  border: 1px solid #d4d4d8;
  border-radius: 6px;
  cursor: pointer;
  transition: all 0.15s;
  white-space: nowrap;
}
.html-btn:hover:not(:disabled) {
  border-color: #667eea;
  color: #667eea;
}
.html-btn.clear:hover:not(:disabled) {
  border-color: #e53e3e;
  color: #e53e3e;
}
.html-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
.action-group {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
}
.generate-btn {
  padding: 8px 20px;
  font-size: 13px;
  font-weight: 600;
  color: white;
  background: linear-gradient(135deg, #667eea, #764ba2);
  border: none;
  border-radius: 8px;
  cursor: pointer;
  transition: opacity 0.2s;
}
.generate-btn:hover:not(:disabled) {
  opacity: 0.9;
}
.generate-btn:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}
.action-hint {
  font-size: 12px;
  color: #bbb;
}
.kb-btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 8px 14px;
  font-size: 13px;
  font-weight: 500;
  color: #4a5568;
  background: white;
  border: 1px solid #d4d4d8;
  border-radius: 8px;
  cursor: pointer;
  transition: all 0.15s;
}
.kb-btn:hover:not(:disabled) {
  border-color: #667eea;
  color: #667eea;
}
.kb-btn.has-sel {
  border-color: #667eea;
  color: #667eea;
  background: #ebf4ff;
}
.kb-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
.kb-badge {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-width: 18px;
  height: 18px;
  padding: 0 5px;
  font-size: 11px;
  font-weight: 600;
  color: white;
  background: #667eea;
  border-radius: 9px;
}

.pref-summary {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  margin-bottom: 10px;
  padding: 8px 12px;
  border: 1px solid #e2e8f0;
  border-radius: 8px;
  background: #fafafa;
}
.pref-summary-label {
  font-size: 12px;
  font-weight: 600;
  color: #718096;
}
.pref-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 3px 6px 3px 10px;
  font-size: 12px;
  color: #4a5568;
  background: white;
  border: 1px solid #e2e8f0;
  border-radius: 14px;
}
.pref-chip-x {
  background: none;
  border: none;
  cursor: pointer;
  color: #a0aec0;
  font-size: 11px;
  padding: 0 2px;
  line-height: 1;
}
.pref-chip-x:hover { color: #e53e3e; }

/* 知识库选择弹窗 */
.modal-overlay {
  position: fixed;
  inset: 0;
  background: rgba(0,0,0,0.4);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 100;
}
.kb-modal {
  background: white;
  border-radius: 12px;
  width: 420px;
  max-height: 80vh;
  display: flex;
  flex-direction: column;
  box-shadow: 0 8px 32px rgba(0,0,0,0.2);
}
.kb-modal-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 14px 16px 10px;
  font-weight: 600;
  font-size: 14px;
  border-bottom: 1px solid #e2e8f0;
}
.kb-modal-close {
  background: none;
  border: none;
  cursor: pointer;
  font-size: 14px;
  color: #718096;
  padding: 2px 6px;
  border-radius: 4px;
}
.kb-modal-close:hover { background: #edf2f7; }
.kb-modal-body {
  flex: 1;
  overflow-y: auto;
  padding: 12px 16px;
}
.kb-modal-hint {
  font-size: 12px;
  color: #718096;
  margin: 0 0 12px;
  line-height: 1.5;
}
.kb-modal-empty {
  font-size: 13px;
  color: #a0aec0;
  text-align: center;
  padding: 20px 0;
}
.kb-group {
  margin-bottom: 12px;
}
.kb-group-head {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 5px 0;
  font-size: 13px;
  font-weight: 600;
  color: #2d3748;
  cursor: pointer;
}
.kb-group-name { flex: 1; }
.kb-group-count {
  font-size: 11px;
  font-weight: 400;
  color: #a0aec0;
}
.kb-doc {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 4px 0 4px 24px;
  font-size: 13px;
  color: #4a5568;
  cursor: pointer;
}
.kb-group-head input,
.kb-doc input { cursor: pointer; }
.kb-modal-footer {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 16px 14px;
  border-top: 1px solid #e2e8f0;
}
.kb-modal-footer .spacer { flex: 1; }
.kb-modal-clear {
  background: none;
  border: none;
  cursor: pointer;
  font-size: 13px;
  color: #718096;
}
.kb-modal-clear:hover { color: #e53e3e; }
.kb-modal-sel {
  font-size: 12px;
  color: #a0aec0;
}
.kb-modal-done {
  padding: 7px 18px;
  background: #667eea;
  color: white;
  border: none;
  border-radius: 8px;
  cursor: pointer;
  font-size: 13px;
  font-weight: 500;
}
.kb-modal-done:hover { background: #5a67d8; }

.stop-btn {
  padding: 8px 18px;
  font-size: 13px;
  font-weight: 600;
  color: white;
  background: #e53e3e;
  border: none;
  border-radius: 8px;
  cursor: pointer;
  transition: opacity 0.2s;
}
.stop-btn:hover:not(:disabled) {
  opacity: 0.9;
}
.stop-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
.extra-info-input {
  width: 100%;
  padding: 10px 12px;
  font-size: 13px;
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "Helvetica Neue", Arial, sans-serif;
  background: #ffffff;
  color: #2d3748;
  border: 1px solid #d4d4d8;
  border-radius: 6px;
  resize: vertical;
  outline: none;
  box-sizing: border-box;
  transition: border-color 0.15s;
}
.extra-info-input:focus {
  border-color: #667eea;
}
.error {
  color: #e53e3e;
  font-size: 13px;
  margin-bottom: 12px;
  padding: 10px;
  background: #fff5f5;
  border-radius: 6px;
}
.log-panel {
  flex: 1;
  min-height: 0;
  border: 1px solid #e0e0e0;
  border-radius: 8px;
  overflow: hidden;
  display: flex;
  flex-direction: column;
}
.log-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 8px 14px;
  background: #f5f5f5;
  font-size: 12px;
  font-weight: 600;
  color: #666;
}
.log-done {
  color: #48bb78;
}
.log-running {
  color: #667eea;
}
.log-waiting {
  color: #ecc94b;
}
.log-content {
  padding: 10px 14px;
  font-size: 12.5px;
  font-family: ui-monospace, SFMono-Regular, "SF Mono", Consolas, "Liberation Mono", Menlo, monospace;
  line-height: 1.7;
  background: #ffffff;
  color: #2d3748;
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  margin: 0;
}
.log-line {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  white-space: pre-wrap;
  word-break: break-word;
}
.log-ts {
  color: #a0a0a0;
  flex-shrink: 0;
  font-variant-numeric: tabular-nums;
  user-select: none;
}
.log-icon {
  width: 1.1em;
  flex-shrink: 0;
  text-align: center;
  user-select: none;
}
.icon-tool { color: #c96342; }
.icon-tool_done,
.icon-result { color: #48bb78; }
.icon-error { color: #e53e3e; }
.icon-system { color: #667eea; }
.icon-user { color: #667eea; }
.log-tool {
  font-weight: 600;
  color: #c96342;
  flex-shrink: 0;
}
.log-text {
  flex: 1;
  min-width: 0;
}
.log-tool_done .log-text { color: #888; }
.log-error .log-text { color: #c53030; }
.log-system .log-text { color: #4a5568; }
.log-info .log-text { color: #718096; }
.log-user .log-text { color: #2d3748; font-weight: 500; }
.log-idle .log-text {
  color: #888;
  font-style: italic;
}
.idle-pulse {
  animation: idle-pulse 1.4s ease-in-out infinite;
}
@keyframes idle-pulse {
  0%, 100% { opacity: 0.4; }
  50% { opacity: 1; }
}
.input-area {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 12px 14px;
  background: #fafafa;
  border-top: 1px solid #e0e0e0;
}
.input-row {
  display: flex;
  gap: 8px;
}
.input-actions {
  display: flex;
  flex-direction: column;
  gap: 8px;
}
.input-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
.input-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  background: #ebf4ff;
  color: #4a5568;
  border-radius: 6px;
  padding: 3px 6px 3px 8px;
  font-size: 12px;
  max-width: 200px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.input-chip .chip-x {
  background: none;
  border: none;
  cursor: pointer;
  color: #718096;
  font-size: 11px;
  padding: 0 2px;
  line-height: 1;
}
.input-chip .chip-x:hover {
  color: #c53030;
}
.claude-input {
  flex: 1;
  padding: 10px 12px;
  font-size: 13px;
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "Helvetica Neue", Arial, sans-serif;
  background: #ffffff;
  color: #2d3748;
  border: 1px solid #d4d4d8;
  border-radius: 6px;
  resize: none;
  outline: none;
  transition: border-color 0.15s;
}
.claude-input:focus {
  border-color: #c96342;
}
.claude-input:disabled {
  opacity: 0.5;
  background: #f5f5f5;
}
.send-btn {
  padding: 8px 18px;
  font-size: 13px;
  font-weight: 600;
  color: white;
  background: #c96342;
  border: none;
  border-radius: 6px;
  cursor: pointer;
  transition: background 0.15s;
}
.send-btn:hover:not(:disabled) {
  background: #b85838;
}
.send-btn:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}
.end-session-btn {
  padding: 8px 18px;
  font-size: 13px;
  font-weight: 600;
  color: #c53030;
  background: #fff5f5;
  border: 1px solid #feb2b2;
  border-radius: 6px;
  cursor: pointer;
  transition: background 0.15s, border-color 0.15s;
}
.end-session-btn:hover:not(:disabled) {
  background: #fed7d7;
  border-color: #fc8181;
}
.end-session-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
.drive-panel {
  padding: 12px 14px;
  background: #fafafa;
  border-top: 1px solid #e0e0e0;
  color: #2d3748;
  font-size: 13px;
}
.drive-row {
  display: flex;
  align-items: center;
  gap: 10px;
}
.drive-icon {
  font-size: 16px;
}
.drive-file {
  flex: 1;
  font-size: 12px;
  color: #6b7280;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.drive-btn {
  padding: 6px 14px;
  font-size: 12px;
  font-weight: 600;
  color: white;
  background: #34a853;
  border: none;
  border-radius: 6px;
  cursor: pointer;
  transition: background 0.15s;
}
.drive-btn:hover:not(:disabled) {
  background: #2d9248;
}
.drive-btn:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}
.drive-success {
  margin-top: 8px;
  font-size: 12px;
  color: #2d9248;
}
.drive-success a {
  color: #c96342;
  margin-left: 6px;
  text-decoration: none;
}
.drive-success a:hover {
  text-decoration: underline;
}
.drive-error {
  margin-top: 8px;
  font-size: 12px;
  color: #c53030;
  word-break: break-all;
}
</style>
