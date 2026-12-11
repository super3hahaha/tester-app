# Gotchas

## 中台 Bug 的 Bearer Token 是短期凭证，不等同于 Mantis API Token

`console.drojian.dev` 的 Bug 接口使用 `Authorization: Bearer <JWT>`，不是 Mantis 的裸 Token；tester-app 保存时会去掉用户可能一并粘贴的 `Bearer ` 前缀，请求时再统一补上。Token 会过期，401/403 应引导重新从 Chrome Network 复制，不能把它当长期密钥。不要要求用户复制完整 cURL：其中还会包含 `aisc` Cookie；接入只保存 Bearer Token。

## MainPage 子页用 v-show，组件不重新挂载

`MainPage.vue` 的所有子页（Sheets/Generate/Compare/Review/BatchReply/Settings）都用 `v-show` 切换，**组件常驻挂载**，`onMounted` 只在 MainPage 首次挂载时跑一次。

后果：任何「在 onMounted 里读一次 localStorage/状态」的子页，在用户去别的子页改了配置再切回来时**不会刷新**。

典型坑：BatchReply Config 页保存配置 → 切到 Run 页仍显示「未配置启用任何应用」，且「拉取候选评论」按钮在 `groups.length===0` 时禁用，连 `handleFetch` 里的兜底重建都点不动 —— 彻底卡死。

修复模式：把 `activeOption` 当 prop 传给子页，`watch` 它，页面变为可见时重新读状态。注意加守卫（如 BatchReplyPage 只在 `fetchedAt===null` 时重建，避免清掉已拉取的候选）。

## Claude CLI 凭据在 macOS 上存钥匙串，不是文件

Claude Code 在 Linux/Windows 把 OAuth 凭据写 `~/.claude/.credentials.json`，但 **macOS 上存系统登录钥匙串**（service 名 `Claude Code-credentials`），该文件在 mac 上根本不存在。

后果：只读文件判断登录态会在 mac 上永远报"未登录"（Settings 页的 Claude CLI 卡片）。

修复：`claude.rs::read_credentials_json()` 先读文件，读不到时在 `#[cfg(target_os = "macos")]` 下回退执行 `security find-generic-password -s "Claude Code-credentials" -w`，钥匙串里存的就是和文件一模一样的 `{"claudeAiOauth":{...}}` JSON。`get_claude_account` 和 `load_claude_token` 都走这个 helper。

## BatchReply：拉取并行 + 匹配按钮没等拉取完成 → 整个 app 被静默漏掉

`handleFetch` 用 `Promise.all` 并行拉取各 app，`fetchOne` 一进来就 `g.candidates = []`。一个 app 拉完、另一个还在飞时，`totalCandidates>0` 已成立。

坑：「匹配模板并填充」「一键提交全部」按钮的 `:disabled` 早期**只看 `totalCandidates===0`，没看 `fetching`**。于是慢拉取的那个 app 还在飞（candidates 暂为 []）时点匹配 → `buildSkillGroups` 里该 group 0 条 → 整个 group 不进 skill 输入 → 永不匹配。之后它拉回来显示出候选但回复是空的，「一键提交全部」只提交有内容的 → 该 app 被静默漏掉。从落盘的 `~/.tester-app/reviews/pending-reviews-*.json`（skill 输入）能看出哪个 group 没进去。

修复：两个按钮的 `:disabled` 都加 `fetching ||`，`generateReplies` 入口加 `if (fetching || groups.some(g=>g.loading)) return`。

## `window.confirm` / `alert` 在 Tauri webview 里不弹、静默返回 false

Tauri 的 webview（WKWebView / WebView2）对同步对话框 `window.confirm()`、`window.alert()` **默认不弹窗，`confirm` 直接返回 `false`**。

后果：任何 `if (!window.confirm(...)) return;` 的代码会被静默拦死 —— 用户点按钮"没反应"。曾导致：评论页 AI 回复弹窗点「确认提交到 Play」无效、批量页「一键提交全部」、配置页「清空配置」全部点了无反应。

修复：**别用 `window.confirm`**。
- 单纯的确认动作（按钮文案已是"确认提交"）→ 直接执行，去掉 confirm。
- 危险/批量操作 → 用**内联两步确认**：第一次点把按钮置为 armed 态（文案变"再点一次确认"+ 变色），4 秒内再点才执行，超时 `setTimeout` 复位。零依赖，见 `BatchReplyPage.handleSubmitAll` / `PlayConsoleConfigPage.resetAll`。
- 真要原生弹窗 → 装 `@tauri-apps/plugin-dialog` 的 `confirm/ask`（异步），需加依赖 + 权限 + 重新 build。

## Claude CLI 并发模型：跨模块并行、同模块互斥、无全局上限

调 claude cli 的有 4 个模块，**各自持有独立的状态锁**（互不感知）：`claude.rs::ClaudeState`（测试用例生成）/ `reply.rs::ReplyState`（评论回复）/ `translate.rs::TranslateState`（模板翻译）/ `analysis.rs::AnalysisState`（评论分析）。每个 State 有自己的 `running` + `child_pid`。

- **同一模块内 = 串行（互斥）**：进入先查自己的 `running`，已在跑直接 `Err`（如「已有回复生成任务在进行中」/「Claude is already running」）。第二次调用被拒，不排队。
- **不同模块之间 = 并行**：锁独立，每个任务 `Command::new(claude_path).spawn()` 起一个**独立 claude 子进程**。回复+翻译+分析同时触发 = 3 个 claude 进程真正并行。

**没有全局并发上限**（lib.rs / 各模块均无 Semaphore）。当前只有 4 个功能，最多 4 个并发进程，不至于打到速率限制，故**刻意不加**全局信号量（2026-06-23 决定）。后续若功能变多、或某模块改成内部批量并发起多进程，撞 429 会是明显信号 —— 届时再加一个跨模块共享的 `tokio::sync::Semaphore`（spawn 前先拿令牌）。

## 单条 AI 回复：后端一次只跑一个，前端必须自己排队 + 按任务路由日志

`reply.rs::ReplyState` 只有一个全局 `running` 锁 + 一个 `child_pid`，`generate_single_reply` 一进来发现 `running` 就直接 `Err("已有回复生成任务在进行中")`。`stop_reply` 也只杀那一个 `child_pid`。`reply-log` 事件是全局广播，**不带任务标识**。

坑：ReviewPage / BatchReplyPage 的 AI 回复弹窗原本是**单例**（一个 `aiReview`/`aiDlg` + 一个 `aiGenerating`）。缩小第一条去回复第二条时，复用同一份状态 → 第二条上来就显示「停止」按钮，根本开不了新生成。

修复模式（纯前端，不动 Rust）：弹窗状态改成**任务列表** `aiTasks: AiTask[]` + `activeTaskId`（展开中的那个，其余以悬浮条堆右下角）。生成走**前端队列**：`enqueueGenerate` 把任务标 `queued` → `processQueue` 用 `genBusy` 串行化，一次只 `invoke` 一个，结束后自动跑下一个排队的（这样永远不会撞上后端的 running 锁）。`reply-log` 监听里路由到 `aiTasks.find(t => t.status==='generating')` 那个任务，不再用全局 ref。停止：`queued` 直接出队不碰后端，`generating` 才 `invoke("stop_reply")`。

## 模板预翻译：app 原生语言码 vs ISO 码必须归一

`~/.tester-app/templates/` 那 224 条模板库的 `translations` 字段 key 用 **app 原生码**（`in` / `zh-rCN` / `zh-rTW`），跟 ISO 码（`id` / `zh-CN` / `zh-TW`）是两套体系。两套码不归一就永远命中不到预存译文、白白实时翻译。**这份模板库现在只给 `ReviewPage.vue` 手动模板回复用**（review-reply skill 已改用内置的 2 条模板 + 批量自拟，不再查这份 `translations` 表，见 decisions.md「review-reply skill 改回「模板命中或自拟」」）。

- 后端（`translate.rs` 经 `templates::is_source_lang`）处理归一：源 `zh-CN` 时目标 `zh-rCN` 视为同源，不翻不存（查询时归一到源直接用 text）。`ReviewPage.vue` 手动选模板回复时同样要按这套映射（`zh-CN`/`zh-Hans`→`zh-rCN`、`zh-TW`/`zh-Hant`→`zh-rTW`、`id`→`in`、`pt-BR`→`pt`）查 `translations`，否则命中不到预存译文。

## 模板翻译分批：每批必须立刻写盘

`translate_templates` 按 `CHUNK=1`（一条模板 × 多语言一次调用）轻量直出分批（不走 skill，见 decisions.md）。**每批 `apply_translations` 立刻落盘**——用户中途点停止（`stop_translate` 杀进程）/ 某批失败时，已完成的批次才不丢。取消返回「已完成部分已保存」，不是整批作废。

## Apps Script 同步 Gmail：emoji 标签必须用 `getUserLabelByName`，不能用 search query

`GmailApp.search('label:⭐mp3cutter-50字+-')` 对含 emoji / 特殊字符的标签**匹配不到**（Google 内部 label id 不是显示名）。
必须用 `GmailApp.getUserLabelByName('⭐mp3cutter-50字+-')` 拿到 Label 对象再 `.getThreads()`。
`gmail-sync.gs` 已按此实现（`LABEL` 常量填显示名，`getUserLabelByName` 取对象），新账号部署时 `LABEL` 改成该账号的标签显示名即可。

## Apps Script 同步 Gmail：`msg.getDate()` 读的是可被污染的邮件头，不是收信时间

`GmailMessage.getDate()` 返回邮件自己的 `Date:` 头，这个头是**发件方设备/客户端自己写的**——若对方系统时钟不对（老旧/被改过时间的安卓机很常见，这批邮件是 App 内反馈邮件，发件方是普通用户手机），头里的时间就是错的。Gmail 网页版打开邮件显示的时间用的是服务器侧 `internalDate`（收信时间戳，不可伪造），跟 `Date:` 头是两个不同的值，可能天差地别（曾出现同步进 Sheet 后日期显示成两年前，但网页端打开同一封邮件显示的是正确的当前日期）。

修复：`getReceivedDate_(msg)` 改用 Gmail 高级服务（Advanced Google Service）`Gmail.Users.Messages.get("me", msg.getId(), {format:"minimal"})` 读 `internalDate`（ms 时间戳），失败才回退 `msg.getDate()`。需要两步手动开通（API 做不到，见 §9.10）：① 编辑器左侧「服务」加 Gmail API；② 若项目绑定自建 GCP 项目，还要去 Cloud Console 手动启用一次 `gmail.googleapis.com`（报错信息会给直达链接）；③ 加完新服务后必须在编辑器里手动跑一次函数走一遍新授权弹窗，否则触发器静默跑会因未授权失败。

## LLM 控不住字数：350 字符必须后端硬校验 + 压缩兜底

模板翻译每条要 ≤ 350 字符（gp 回复硬限制），但**光靠 prompt 约束 LLM 字数不可靠**——haiku 实测把俄语模板翻成 371（俄/德/法/西比英文长 20-30%，直译就超）。`translate.rs` 三层兜底（单条重译 / 批量补全都走 `translate_one_batch`，故都生效）：
1. prompt 把 350 写成硬上限、提示长语言主动精简（`build_prompt`）。
2. 每批翻完按 `char_len`(=`chars().count()`) 校验，超 350 的发**一次压缩调用**（`build_compress_prompt`）改写到限内。
3. 仍超的：写入但 emit `⚠ 仍超` 日志 + 前端编辑行字符数标红；单条重译完成后红 banner（无弹窗看不到日志，靠前端扫）、批量完成消息汇总「N 条仍超」。
- 字符计数前后端要对齐：后端 `chars().count()` / 前端 `.length`，对 BMP 字符（俄/中/拉丁）一致，emoji 会差一点（少见，可接受）。

## AI 生成回复的知识库注入：必须按 packageName 解析产品，不能信前端传的 product

知识块（含反馈邮箱等）按**模板产品名**存：`~/.tester-app/review-analysis/{product_prefix}.md`（如 `xfolder.md`）。
但前端 `generate_single_reply` 传的 `product` 参数是 **app 显示名**（`appLabel` / `displayName`，如 "File Manager"），不是模板产品名（"XFolder"）。
所以后端读知识块**必须** `product_for_package(package_name)` → 产品名 → `read_knowledge(产品名)`，与 analysis.rs 一致；
**不能**直接 `read_knowledge(前端传的 product)`——会用 "File Manager" 找不到 `xfolder.md`、返回空知识块。

踩坑现象：知识库明明配了 `filemanager.feedback@gmail.com`，但 AI 回复里填成了 `xxtester2026@gmail.com`（**用户自己的账号邮箱**）。
根因两层：①知识块读空（上面的 product 错配）→ 模型没邮箱可用；②子进程 `claude --print` 继承了 Claude Code 账号上下文（`~/.claude/CLAUDE.md` + userEmail 注入），模型就抓了账号邮箱顶上。
修复①即可——知识块正确注入后模型用知识库里的邮箱。但要记住子进程会带账号身份信息，prompt 里凡是"不确定就别编"的字段（邮箱/版本号等）都得靠知识块显式喂。

## 多账号：迁移用 email-key、登录用 sub-key 会撞同一账号 → 必须启动去重

多账号存储 key 用 Google `sub`（OpenID 唯一 ID），但**首启迁移旧单账号时拿不到 sub**（旧 `auth-user.json` 没存 sub，迁移是同步逻辑不便调 userinfo API），只能回退 email 当 key。
于是同一个 Google 账号可能在 `accounts/` 下有两份：`accounts/<sub>/`（正常登录）+ `accounts/<email>/`（迁移残留），下拉里显示**重复账号**。
`start_login` 的按-email 去重只在「运行中重新登录该账号」时触发，迁移残留若用户从不重登就永久共存。
修复：`AuthState::new()` 在 `load_accounts_from_disk` 后调 `dedup_accounts()`——同 email 优先保留带 sub 的、删掉无 sub 的 email-key 残留，并把指向被删 key 的 `active` 重映射到 sub-key 后落盘。这样迁移撞车启动即自愈。
教训：两套 key 来源（迁移 vs 登录）天然不统一，**任何"按内容算 key"的存储都要在加载层做一次按业务唯一键的去重**，不能只在写入路径去重。

## 定时通知：窗口不在前台/被遮挡时，JS 定时器可能被系统挂起（不只是「app 没开」才会迟发）

最初假设"进程活着即可，窗口最小化/不展示也不影响"（见 decisions.md 方案 A）。实测发现：电脑没睡眠、app 进程也在跑，但窗口**长时间不在前台**（被其它窗口遮挡/最小化）时，`setInterval` 仍可能被系统/WebKit（Tauri macOS 用 WKWebView）挂起而不按时触发——配置 10:10 发送，实际到用户把窗口切回前台的 10:31 才触发（说明定时器在后台期间没跑，一恢复前台立刻补发）。
跟章节七「坑 1」的睡眠场景是同一类问题、触发条件更宽：不止睡眠会错过，**长时间不可见的窗口也会**。
**已解决（改到后端方案 B）**：定时逻辑已整体搬到 Rust `schedule.rs`（后台 std 线程），原生线程不受 webview 节流影响，窗口最小化/后台/被遮挡都准点。前端定时器（`scheduleDriver.ts`/`scheduledFetch.ts`）已删除。详见 decisions.md「定时通知从前端定时器改到后端线程」。
教训留档：**任何"必须按时/在后台跑"的逻辑都别放在 webview 的 JS 定时器里**——WKWebView 会在页面不可见时挂起 setInterval/setTimeout。要后台可靠执行就放后端原生线程。

## 定时通知：后端刷新了评论快照，ReviewPage 不会自动重读（要 emit 事件推一把）

ReviewPage.vue 是 v-show 常驻挂载，`onMounted` 只在首次跑一次读快照。后端定时线程在后台
拉完评论、把 `reviews-cache/{账号}__{包名}.json` 更新了，但 ReviewPage 早已挂载、内存里
还是旧数据 → 用户进页面看不到定时拉到的评论，还得手动点「拉取」。
修复：`schedule.rs::execute_and_notify` 巡检完 emit `scheduled-fetch-done`（带 account key），
ReviewPage 监听该事件、非手动拉取中就 `restoreLastView()` 重读快照。冷启动本就会在 onMounted
读盘、无此问题；这个事件专治「app 一直开着、定时在后台刷新」的场景。
教训：**后端在后台改了前端已加载的持久化数据，必须主动 emit 事件通知前端刷新**，不能指望
常驻组件自己发现（v-show 不重挂、onMounted 不重跑）。BatchReplyPage 现在也监听同一事件。

## 两个页面共享一份数组：upsert 必须原地 splice，不能整体换新数组

`reviewsStore.ts` 让 ReviewPage / BatchReplyPage 共用同一份评论数组。刷新时如果写成
`e.list.value = next`（换引用），先前把这个数组存进自己 ref 的那一页仍指向旧数组 →
它看不到本次新拉到的评论，两页展示的评论就又不一致了（回复状态因为对象是同一批还能同步，
更隐蔽）。所以 upsert 用 `splice(0, len, ...next)` 原地改，引用全程不变。
同理，`markReplied` 是**原地改对象属性**而不是替换对象——替换会断掉另一页持有的引用。

## 提交列表会自我重排时，别按下标提交

Batch Reply「一键提交全部」原来收集的是 `{group, 下标}`。回复成功后 `markReplied` 会把这条
标成已回复，候选列表随即被 `syncCandidates` 重排（这条移出/沉底），循环里后续的下标就指向
了**别的评论** → 会给错误的评论发出回复。改成收集候选对象本身再提交。
教训：**任何「边遍历边改动同一个响应式列表」的批量操作，都要抓对象不抓下标。**

## Vue `computed` 会永久缓存 `new Date()` —— 常驻 app 跨天不更新

**现象**：`ReviewPage.vue` 日期选择器把「今天」置灰。系统时间明明是当天，`<input type=date>` 却禁掉了最近几天。

**根因**：`computed` 只在**响应式依赖**变化时重算。若 getter 里调 `new Date()` / `Date.now()`（非响应式），首次求值后结果被**永久缓存**，永不更新。

```js
const maxSelectableDate = computed(() => todayIso());  // ❌ 首次算完就冻结
```

这个 app 是**常驻巡检工具**（用户长期挂着不重启），所以缓存问题会实际暴露：computed 停在 app 打开那天的日期，之后每跨一天，「今天」就多被置灰一格。

**修复套路**（见 `ReviewPage.vue` 的 `dayTick`）：
1. 加一个响应式信号 ref（`const dayTick = ref(0)`），getter 里 `void dayTick.value` 显式建立依赖。
2. 跨天时 `dayTick++` 触发重算。
3. 跨天检测双保险：`visibilitychange`（切回窗口时）**+** `setInterval` 每分钟兜底——因为前台常驻时 `visibilitychange` 根本不触发。`onUnmounted` 记得 `clearInterval`。

**推广**：本项目任何"依赖当前时间"的 computed/派生值都有这个风险（因为 app 常驻）。凡是 getter 里出现 `new Date()`、`Date.now()`、"今天/本周/最近 N 天"，都要问一句"跨天后会不会自动更新"。

**顺带**：跨天判断别用 `toDate.value === today`（用户手动选历史日期时会误触发平移），用 `maxSelectableDate.value === today` 只在真跨天时动。

## App 图标两个坑：dev 模式不会自动更新 + macOS 标准比例是 80.5%

**坑 1：改了 `src-tauri/icons/` 里的图标，`tauri dev` 重启后 Dock 图标还是旧的。**

根因：图标是 `generate_context!` 宏在**编译期**嵌进 Rust 二进制的，cargo 不追踪图标文件的变化，所以改图标不会触发重编译，dev 二进制里永远是旧图。

修法：`touch src-tauri/src/lib.rs`（`generate_context!` 所在文件）强制重编，再跑 dev。验证方法：从二进制里提 PNG 看 bbox（`re.finditer(b'\x89PNG\r\n\x1a\n', data)` + PIL getbbox）。

**坑 2：图标内容占画布的比例，macOS 标准是 80.5%（1024 画布上 824px）。**

- 满铺 100% → Dock 里比别的图标大一圈（v1.0.2~v1.0.4 的问题）
- 缩到 73% → 又偏小（e4b22ca 修过头了）
- 正确做法：圆角方形图形占画布 80.5%、居中、四周透明。源图从 ac8c859 的 icns 里提 1024px 版，缩放到 824px 贴到 1024 透明画布，再 `npx tauri icon`。

**坑 3（顺带）**：新版 tauri CLI 的 `tauri icon` 会额外生成 `icons/android/`、`icons/ios/` 和 `64x64.png`，本项目不用移动端，生成后要删掉。

另外：已安装的 `/Applications/tester-app.app` 是 ad-hoc 签名，可以直接替换 `Contents/Resources/icon.icns` 后 `codesign --force --deep -s -` 重签 + `killall Dock` 热更图标，不用重新打包。

## GeneratePage「Upload to Drive」按钮不出现 = skill 把 xlsx 存去了别处

按钮显示条件是 `done && latestExport`（[GeneratePage.vue](../src/pages/GeneratePage.vue)），`latestExport` 来自 `find_latest_export`（[sheets.rs](../src-tauri/src/sheets.rs)），**只扫描 `~/.tester-app/exports/` 目录**，不是全局搜文件。

以前 `run_claude_task` 拼给 Claude 的 prompt（[claude.rs](../src-tauri/src/claude.rs)）从没明确告诉它最终 xlsx 要存哪——完全依赖 `/test-case-generator` skill 自己"猜对"目录。一旦 skill 内部 `pip install` 失败走兜底方案（比如这台机器只有 `pip3`），Claude 会自己选一个"看起来合理"的地方存（比如 `~/Downloads/xxx.xlsx`），导致扫描目录里找不到文件，按钮就不出现，用户会以为这功能没做。

修复：`run_claude_task` 现在会预先创建 `~/.tester-app/exports/`，生成一个带时间戳的绝对路径，并在 prompt 里显式要求"必须存到这个路径，即使兜底方案也要落到这"。**这类"生成产物要被 app 后续扫描/消费"的功能，prompt 里必须给绝对路径，不能指望 skill 文档里的相对路径约定（如 SKILL.md 的 `--output output.xlsx`）在所有分支都被遵守。**

## Gmail 同步表的「附件」列：无附件写的是字符串「无」，不是空

[gmail-sync.gs](gmail-sync.gs) 的 `extractAttachments_()` 在没附件时 **return "无"**（不是空串），有附件才写 `名字1; 名字2`。

所以任何「是否有附件」的判断都必须写成 `v && v !== "无"`，只判非空会导致**每封邮件都亮 📎**。踩过：`FavoriteMailsPage.vue` 新写 `hasAttachment()` 时只判了非空，`GmailPage.vue` 里的老实现是对的。同理，正文/机翻等列如果哪天也加了这种「占位字符串」，前端判空都得跟着改——**别假设「空数据 = 空字符串」，这张表是 Apps Script 写的，占位符由 gs 决定。**

## Gmail 同步不能用「未读」当队列游标（会永久丢邮件）

**现象**：用户对我方回复的追问，在 Gmail 里能看到，但表里和 app 里永远没有。

**根因**：Gmail 的「标记为已读」是按**整条会话**生效的，而且网页端点开会话就会自动标已读。旧版 `syncOneLabel_` 用 `if (!msg.isUnread()) continue` 筛待同步邮件，所以只要一封新邮件在脚本跑之前被人看过一眼（回复完顺手标已读、或纯粹点开瞄了下），它就被永久跳过——脚本每天只跑一次，人点邮件是随时的。

**实测证据**（2026-08-07，`gmail-audit-missing.gs` 对账 + 同一次 `syncMail()` 的天然对照）：

| 邮件 | 同步前状态 | 结果 |
|---|---|---|
| FADIL（用户追问，被手动点开过） | 已读 | **没进表，且再也不会进** |
| Kirill（用户追问，没点开） | 未读 | 正常入表 |

同一次运行、同一个标签，唯一变量就是已读状态。

**修法**：判重游标改用「表里有没有这个 messageId」（`getExistingMessageIds_` 本来就有），已读状态降级为纯视觉提示。

**改的时候必须一并处理的两件事**（否则引入新 bug）：
1. **显式排除我方发出的邮件**（`isFromMe_`）。原来靠「自己发的天然是已读」顺带过滤掉了，不看已读之后，我方回复会被当成用户来信写进表。
2. **加时间窗口剪枝**（`SYNC_WINDOW_DAYS`）。老邮件原本被已读状态挡着，换判重方式后会被一次性翻出来重灌——尤其是 `gmail-clear-backlog.gs` 清到独立表格的那批历史积压。用 `thread.getLastMessageDate()` 在 `getMessages()` 之前剪枝，消息级再用 `internalDate` 卡一道。

**顺带澄清一个误解**：旧代码的「只扫未读」并不省时间。`isUnread()` 是在 `thread.getMessages()` **之后**在内存里判的，扫描范围完全由 `MAX_THREADS` 决定，和已读状态无关（真正靠未读缩小服务器侧范围的写法是 `GmailApp.search("... is:unread")`，见 `gmail-clear-backlog.gs`）。实测 200 个线程全量遍历约 24 秒，50 个线程约 6 秒，离 Apps Script 6 分钟上限很远；耗时大头一直是逐封 `translateZh_` 机翻。

**往 HEADERS 末尾加列时**：`ensureHeader_` 旧实现只看第一格是不是 `messageId` 就 return，老表永远补不上新列头，app 侧 `colIndex` 会一直返回 -1。已改成逐列比对。

**必须有会话级 try/catch**：Gmail 会偶发 `Gmail operation not allowed`（读某个会话时抛）。关键是它**是间歇性的，不是某封邮件的固有属性**——实测同一个会话 18:32 那次正常、18:38 那次就炸了。旧版只有标签级 try/catch，一次偶发 = 该标签当次 150 个会话全部作废。现已改成每个会话独立 try/catch，失败的跳过并打印 threadId 链接。同理，写表之后的「打标签」「标已读」也各自 try/catch——它们是锦上添花，数据早已落表、判重也不依赖它们，不该让它们把整次同步判成失败。

**中断是安全的**：换成 messageId 判重后，执行超时/报错被掐断都可以直接重跑——已入表的跳过、没写完的接着写。旧版靠「未读」出队则存在「标了已读却没入表」的丢失窗口（所以旧代码才必须严格保证先写表后标已读）。

---

## skill 目录是同步产物，改了会被覆盖

`~/.claude/skills/<name>/` **不是源头**。`skill_sync.rs` 从 GitHub latest release 下载
zipball，**备份旧目录后整目录替换**（`sync_one` → `backup_existing_skill` →
`extract_zipball_to_skill_dir`）。

**直接改 `~/.claude/skills/` 里的文件 = 白改**，下一次同步就没了（2026-09-17 实测：
新增的 `extract_html.py` 连同 SKILL.md 改动在一次同步里被整体还原成 v1.9.6）。

源头在各自的 repo（`SKILLS` 常量里写死）：

| skill | repo |
|---|---|
| test-case-generator | super3hahaha/test-case-generator |
| review-reply | super3hahaha/review-reply |
| prd-risk-profiler | super3hahaha/prd-risk-profiler |

正确流程：改 repo → push + tag `vX.Y.Z` → GitHub Actions 打 `.skill` 包发 release →
app 里同步。

**本地试跑技巧**：想在发 release 前先验证效果，可以把改动直接 cp 到
`~/.claude/skills/<name>/`，但 **`.tester-app-version` 要保持远端那个旧版本号**。
`sync_one` 在 `local == remote` 时判定 up_to_date 直接返回，不会覆盖；
一旦把版本文件改成新号（本地 v1.10.0 ≠ 远端 v1.9.6），反而会触发下载覆盖，
把本地改动冲掉。测试期间也别在 app 里点强制同步。

## HTML 需求文档不能直接 Read

需求文档改出 HTML 格式后，单文件通常几 MB，但 **95%+ 是 CSS 和内嵌 base64 图片**。
实测 `MP3 Cutter 2.3.7 需求.html`：2,715,822 字符原文件 → 正文只有 1.7 万字符 + 24 张内嵌图。

直接 Read 会一次性撑爆上下文。skill 侧已加硬规则（关键规则 6）和 `scripts/extract_html.py`：
正文转 Markdown（表格数值无损）、base64 图片还原成独立文件、正文留 `[[IMAGE: ...]]` 锚点按需读。

**HTML 没有页码，用 `--sections` 按章节分批**（等价于 PPT 的 `--slides`）。分节依据逐级降级：
`<section>` 标签 → `div[id]` 锚点 → hN 标题。

⚠️ **节标题不能取「节内第一个 h 标签」**：需求 HTML 的章节标题常做成带 class 的 div
（`<span class="num">§2</span> 全局宽布局框架`），而节内正文里反倒有 `<h4>▸ 布局规则</h4>`
这种小标题——按 h 标签取会把每节都标成「▸ 布局规则」。改成取节内开头的前几行文本。

⚠️ **图片编号必须全文全局**，且在分节之前完成编号。否则分批提取（先 §3 再 §5）时
编号会各自从 1 开始，第二批把第一批的图覆盖掉。

## extract_html.py 现在有两份

2026-09-20 起 `test-case-generator` 和 `prd-risk-profiler` 两个 skill 仓库各存一份
逐字相同的 `scripts/extract_html.py`。选复制而不是跨 skill 引用，是因为 skill 要能
单独分发（引用别的 skill 目录，等于假设那个 skill 也装了）。

**代价：改一处必须同步另一处。** 改完用 `diff` 确认两份仍然一致。

## 非交互调用的 skill 不能反问

`prd_supplement.rs` / `prd_risk.rs` 都是 `--print` 一次性调用：prompt 从 stdin 喂完就关，
**没有第二轮**（不像 Generate 页有 `send_claude_input` + `--resume` 能续聊）。

HTML 提取脚本支持 `--info` 列章节目录再挑章节，skill 在真人场景下的习惯就是「先列目录、
问一句做哪几章」——这套习惯撞上非交互调用会直接把任务卡到超时。所以这两处的 prompt 里
显式写了「本次是非交互调用，不要反问章节，直接全文提取」，SKILL.md 里也写了同一条规则。
**两边都要写**：只写 prompt，skill 换个版本可能就忘了；只写 SKILL.md，prompt 里没上下文
说明它就判断不出自己是不是被非交互调用。

## Play 评论 API 的 7 天窗口只卡「列表」，不卡「回复」

`androidpublisher` 的 **reviews.list 只返回最近约 7 天**内提交或被修改过的评论，没有任何参数能翻更久。

但 **reviews.reply 不受这个窗口限制** —— 只要手上有 reviewId 就能回。**2026-09-21 用户实测**：收藏评论页里那些早已超出 7 天窗口的评论，走 `reply_to_review` 提交成功。官方 [reply 参考页](https://developers.google.com/android-publisher/api-ref/rest/v3/reviews/reply) 也确实没写任何时限（社区里「超窗口不能回」的说法不准确，别再照抄）。

对我们的意义：

- `reviews-cache/` 快照累积保留 180 天（合并写在 `save_reviews_snapshot`），本地留住的旧评论**既能看也能直接在 app 里回**，不需要「超窗口就跳 Console 网页」这类兜底。
- 收藏评论（`review-fav-v1`）存的是整条快照、永不过期，同理照常可回。
- 真正不可逆的只有「本地没拉到」——超过 7 天没拉取的那段，API 再也给不回来，是永久缺口。

## 定时巡检 + 长假：Telegram 报告不是完整存档

`max_items_in_msg` 默认 **5**：每次推送每个区段最多列 5 条正文（还截到 40 字），其余只给「（其余 N 条见 app）」。长假期间要靠 Telegram 回溯全部评论的话，得先把这个值调大 —— 否则真正的完整数据只在本地累积快照里。

## 输入框「回车提交」要排除输入法上屏

中文输入法里按回车是「确认拼音上屏」，`@keydown.enter` 照样会触发 → 直接把拼音字母当内容提交（比如建出一个叫 `shantui` 的标签）。凡是「回车=提交」的输入框都要先判 `e.isComposing || e.keyCode === 229` 再 return。已处理：`TagPicker.vue` / `TagManager.vue`。老页面里其它 `@keydown.enter` 没逐个排查。

## 浮层放在 overflow 容器里会被裁掉

GmailPage / FavoriteMailsPage 的卡片第一行 `.mi-row1` 是 `overflow: hidden`（为了单行截断），详情弹窗是 `overflow-y: auto`。里面的 `position: absolute` 下拉浮层会被裁。`TagPicker` 的做法：`<Teleport to="body">` + `position: fixed` 按按钮 rect 定位，滚动/resize 时直接关闭。以后在卡片里加下拉菜单照抄这个。

## Codex 非交互接入

- 普通任务 `--ephemeral`，需续聊的用例任务不能加；续聊用 `exec resume`，不能混用 Claude 的 session ID。exec 的 sandbox/add-dir 参数放在 resume 子命令之前。
- Codex 登录凭证可能在 Keychain 或 CODEX_HOME；不要用 `auth.json` 文件存在与否判断，调用 `codex login status`（有超时）。
- stdin 大输入和 stderr 大输出要并发 drain；仅等待 child 再读管道会死锁。最终输出文件名需每次唯一，否则多功能并行生成可能互串。
- `~/.claude/skills` 只是本 App 的共享 skill 存储位置，Codex 不需要安装 Claude CLI；缺 skill 则去设置更新。skill 的相对资源路径必须绑定其目录。
- skill 模式有沙箱：只授予本次任务目录。脚本如果需要在别处安装依赖会明确失败，不能把它当作成功产物。
## Chrome 资料列表依赖读取其他应用的数据目录

`list_chrome_profiles` 从 `~/Library/Application Support/Google/Chrome/Local State` 读 `profile.info_cache`。macOS 隐私权限拒绝该路径时会返回 `Operation not permitted`，旧前端把错误吞掉，浏览器下拉框只剩「系统默认浏览器」。Gmail 与 App Script 页现在优先引导用户到「系统设置 → 隐私与安全性 → 文件与文件夹」为 tester-app 开启“应用程序数据”访问权限，并提供重新读取；暂不授权时，可在目标 Chrome 窗口打开 `chrome://version`，把「个人资料路径」末段（如 `Profile 1`）手动填入，仍可用 `--profile-directory` 打开对应资料。不要仅凭选项为空判断 Chrome 里没有其他账号。
