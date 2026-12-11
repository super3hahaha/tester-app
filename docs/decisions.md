# 架构决策记录

## 中台 Bug 复用现有统一 DTO，认证先用手动短期 Token（2026-12-10）

- 新中台不是 MantisBT；只读列表和详情分别为 `/bug-manage/list`、`/bug-manage/info?id=`，认证使用短期 Bearer Token。用户只在项目结束时偶尔使用，因此先接受手动粘贴、过期再换，不引入浏览器扩展、Chrome Cookie 读取或完整 SSO。
- 中台响应映射到已有 `MantisIssueSummary/MantisIssueDetail`，BugPage 后半段的筛选、多选、导出、风险画像保持单路径；类型名暂不重命名，避免无收益的大范围迁移。
- 中台当前未确认独立项目清单接口，列表全量分页后从每条 `projects` 聚合项目；全量结果落本地缓存，选择项目只做前端过滤。代价是首次连接请求较多，但符合低频使用场景。
- Token 落 `~/.tester-app/taskflow-config.json`，Unix 权限设为 `0600`；不保存用户曾贴到聊天里的 Cookie。401/403 直接提示重新复制 Token。

## Generate 页本地图片复用 Slides 图片管线（2026-12-09）

- 本地导入入口接受 1 个 HTML 或多张 `png/jpg/jpeg/webp/gif`，也允许 HTML 与图片同批选择。
- 图片直接合入 `pptxPaths`，复用 prompt、模型图片参数、manifest 和反馈附件链路；只有 HTML 写入 `htmlPath` 并运行提取脚本，避免为本地图片另建后端协议。

## skill 优化的反馈回流走 Telegram bot，不走 GitHub/server

- **场景**：用户（测试人员）不懂 Git；维护者（xxtester2026）一人优化 skill；前期只有几个用户。
- **选择**：在 ComparePage 加"反馈"按钮 → 打包 zip → Telegram sendDocument 直接进维护者的私聊。
- **拒绝的方案**：(a) GitHub PR 流程 — 用户不会用；(b) 自建后端 + 审核 — 早期 ROI 太低；(c) 公共 marketplace — 不成熟。
- **可演进**：单点上限大概是几十用户/每月几十次反馈。超出后再迁到 Cloudflare R2 + 极简后端。

## 反馈关联键用 Drive ID，不用文件名/时间戳

- AI 版 Sheet 上传到 Drive 后拿到的 `drive_id` 是稳定 ID，用户改名 / 移动文件夹都不影响。
- GeneratePage 上传成功后写 `~/.tester-app/manifests/{drive_id}.json` 记录源 CSV / PPTX / 页码。
- ComparePage 选 AI Sheet 时 `file.id` 就是 drive_id，反查零成本。
- 旧数据 / 粘贴 URL 选的 sheet 没 manifest，反馈降级到"无源文件"，不阻塞流程。

## bot token 编译期嵌入，附带运行时 json 兜底

- **主路径**：`option_env!("TELEGRAM_BOT_TOKEN")` + `option_env!("TELEGRAM_CHAT_ID")`，build 时设环境变量 → token 进二进制 → 发版给用户。
- **兜底**：`~/.tester-app/telegram.json`（`{bot_token, chat_id}`），用于 dev 调试不重新 build。
- 没有任何一个时，前端 `is_feedback_configured()` 返回 false，反馈按钮直接不显示。
- token 泄漏的最坏后果：攻击者往维护者私聊塞垃圾。bot 不加任何群、chat_id 写死自己 → 风险可控；BotFather 一键 revoke 即可。

## diff 脚本不走 Claude CLI

- `diff_testcases.py` 是确定性纯函数，没必要 LLM 介入。
- compare.rs 直接 `include_str!` 内嵌脚本，运行时落盘后 `python diff_testcases.py` 跑。
- 节省 LLM 启动开销（数秒～十几秒）+ token 消耗。
- skill 的"调用"本质只是"运行这个脚本"，去掉中间层。

## Skill 分发走 GitHub Releases 热更新，不打进二进制

- **场景**：维护者高频优化 skill（每周可能多次），但 app 本身改动不多；用户都是非技术人员。
- **选择**：skill 源码放公开 GitHub 仓库，维护者用 GitHub Releases 打 tag 发版（如 `v1.8.0`）；app 启动时拉 `/releases/latest` 比对 tag_name，不一致就下 release 的 zipball 覆盖到 `~/.claude/skills/{name}/`。
- **拒绝的方案**：(a) `include_str!` 打进 binary — 每次优化都要重新发版，用户重装，太重；(b) commit SHA 比对 — 每次普通 push（typo、注释、refactor）都触发用户更新，噪声大；(c) 手动 `version.txt` 文件 — 跟 release tag 重复，且容易忘 bump。
- **为什么 release 而非 commit**：维护者明确的"发布"动作 = 用户的"更新"信号。维护者能在 master 自由迭代/试错，只在认为稳定时打 tag；用户得到的永远是经过维护者审视的版本。
- **可演进**：当 skill > 3 个时，把 hardcoded 列表挪到远程 manifest（也是 raw GitHub URL），加 skill 不用改 app。
- **回退保障**：覆盖前把旧版整目录 rename 到 `~/.tester-app/skill_backups/{name}_{old_version}_{ts}/`；解压失败自动 rename 回去；用户能手动从 backups 翻回任意旧版。
- **不需要 GitHub token**：公开 repo + 公开 API，60 req/hour/IP 远远够用（启动 1 次 + 手动按钮）。

## Slides 缩略图缓存：key 用 objectId，失效用 revisionId

- **场景**：用户在 Google Slides 里改一页文字 / 插入一页 / 删一页 / 重排，本地缓存必须能正确失效，否则 SlidesPage 会显示错位/过期的图。
- **缓存 key 用 slide 的 `objectId`**：而非页码（`1.png`）。`objectId` 在重排/插入/删除时保持稳定，原图自动跟随到新位置；页码会"右移"导致 N 号文件指向不同内容。
- **整 presentation 级失效用顶层 `revisionId`**：Slides API 的 presentation 顶层有 `revisionId`，任何修改都会变。在 `~/.tester-app/thumbs/{presentation_id}/.revision` 记录上次拉取时的值；不一致就 `rm -rf` 整个目录重拉。
- **为什么不做 per-slide 失效**：Slides API 不暴露 per-slide revisionId，无法判断到底哪页变了。要么挨个比缩略图二进制（贵），要么全清重拉（简单+正确）。一个 ppt 几十张图全重下的成本可接受。
- **崩溃恢复**：`.revision` 在清完旧目录后立即写入，下载是异步 spawn 的。崩了的话已落地的 png 仍属于当前 revision，下次启动只补缺失，不会全清重拉。
- **刷新按钮**：SlidesPage 三个刷新入口（左栏文件列表 / 预览栏当前 ppt）。后端永远比对 revisionId，refresh 没改动时是空操作（不重复下载），所以频繁点也无害。

## Play Console 评论走 API 而非 URL 跳转

- **场景**：测试人员想按星级 / 回复状态 / 日期范围筛选评论看，过去靠在 Chrome 里点 Play Console。
- **选择**：用 Google Play Developer API（`androidpublisher.googleapis.com`）的 reviews 端点直接拉评论数据进 app；服务端不支持任何筛选 → 一次拿 7 天全量，本地过滤。
- **API 硬限制**：Reviews 端点只返回最近 **7 天**评论。超过 7 天得另走 GCS CSV 归档（未实现）；ReviewPage 顶部明确写了"最近 7 天"以免误导。
- **package_name vs 数字 ID**：Play Console URL 里的 `4973223441657725559` 是 Console 内部 app id，API 必须用包名（`files.fileexplorer.filemanager`）。两个 ID 都在 ReviewPage 表单里存着 —— 包名给 API 用，数字 ID 给"在 Console 打开"兜底按钮用。
- **OAuth scope 升级**：往 `auth.rs::start_login` 的 scope 串加了 `androidpublisher`，但**老的 refresh_token 绑的是老 scope**，不会自动升级。reviews.rs 检测 401 / `ACCESS_TOKEN_SCOPE_INSUFFICIENT` 时返回 `NEED_RELOGIN_SCOPE:` 前缀错误，前端提示用户 Logout 后重登；登录页本来就带 `prompt=consent`，重登时会重新弹同意页带新 scope。
- **拒绝的方案**：(a) 纯 URL 跳转 — 每次都要在浏览器手动操作，且数据没法进入 app 后续做分析；(b) Service Account — 当前用户没权限把 SA 加到 Play Console 用户列表里。
- **应用列表来自 Reporting API**：Publisher API 没有 "list my apps" 端点，只能用 Reporting API 的 `apps:search`（`playdeveloperreporting.googleapis.com/v1beta1/apps:search`）。它需要一个**独立的 OAuth scope** `playdeveloperreporting`，且在 GCP 里是**独立的 API**，必须单独启用「Google Play Developer Reporting API」—— Publisher API 已启用并不代表 Reporting API 也启用。漏启时会报 403 `SERVICE_DISABLED`，错误信息里直接给启用 URL。
- **保留 URL 兜底按钮**：复杂筛选 / 7 天以外的评论 / 网页回复仍走 Console，按当前表单参数拼 URL 后用 `openUrl` 打开（不能用 `target=_blank`，见 [[gotcha-tauri-open-url]]）。注意 Console URL 必须用**数字 ID**（developerId + appId），API 不返回这俩 → 在 ReviewPage 的"Play Console 跳转设置"折叠区里手动维护。

## diff 脚本两份拷贝 + build.rs 自动同步

- 上游源：`C:\Users\chenj\Documents\trae_projects\diff\scripts\diff_testcases.py`（独立项目）
- 仓内 vendored：`src-tauri/scripts/diff_testcases.py`（被 include_str! 编译进二进制）
- `build.rs` 每次 build 前对比并覆盖；上游不存在时静默跳过（保证别人机器上可独立 build）。
- 为什么不直接读上游路径：path 写死在二进制 = 只能在维护者机器上跑。

## 批量回复「人工处理」标记按 review_id 持久化

- **场景**：批量回复前人工先筛一遍，把**不适合走 AI 模板批量**的评论标出来。这些评论里有的确实不用回复，有的需要回复但模板不合适（用户会手动写或用 AI 单条回复），有的是对 AI 已生成的文案不满意、想单独盯着看再发。
- **语义几经调整**：最初（v1）标记只排除「匹配模板并填充」，不影响一键提交全部——结果用户反馈：对 AI 生成的回复不满意时点「人工处理」，实际诉求是「这条先别跟着一键提交走」，而不是「这条不参与模板匹配」。所以**现在标记同时排除「匹配 / AI 生成回复」和「一键提交全部」**，仍可手动填写 / AI 单条回复 / 逐条点「提交」。之前 v1 版本文档里提到的"曾经踩过反向的坑"（标记误把输入框也禁用、连手填提交都不让）依然作数——教训是"标记别连累手动操作"，跟这次改动（标记该不该拦一键提交）是两件事、不冲突。
- **实现**：`Candidate` 加 `manual` 字段；`buildSkillGroups` 跳过 `manual` 项（不参与 AI 生成），`canBulkSubmit` 也排除 `manual` 项（不参与一键提交）；`totalSubmittable` 依赖 `canBulkSubmit`，输入框 / 逐条提交按钮一律不看 `manual`（手动路径永远可用）。
- **为什么要持久化**：候选每次拉取都重建（走 `syncCandidates` 按 review_id 增量对齐），而被标记的评论在 Play 上仍是未回复态、每次拉取都会重现。不落盘标记就会丢。
- **只存 id 列表**：`localStorage` key `batch-reply-manual-ids-v1` 存 `review_id` 字符串数组，拉取时回填到 `candidate.manual`。不存整个 candidate —— 评论内容/译文每次重新拉，只有"用户的标记意图"需要跨拉取保留。
- **取消标记即恢复**：取消后该评论重新参与模板匹配 + 一键提交，标记从 Set 里删掉并落盘。

## 模板数据从 skill 自带 data/ 迁到 app 管理的独立目录

- **背景**：review-reply 的回复模板原本是 `xlsx → build_templates.py → templates.json + index.json`，随 skill 经 skill_sync 同步到 `~/.claude/skills/review-reply/data/`，skill 运行时读自带目录。改模板要改 xlsx → 跑脚本 → push → 等同步，非技术使用者改不动。
- **选择**：在 app 里加「模板管理」页，模板落 `~/.tester-app/templates/`（独立于 skill），skill 改成从这里读——路径由 `reply.rs` 通过 `--add-dir` 授权 + prompt（「模板数据目录：…」）显式传给 skill。
- **为什么不直接写 skill 的 data/**：skill_sync 更新 skill 时会覆盖 `~/.claude/skills/review-reply/`，写那里会被冲掉；且让 app 耦合 skill 内部路径不干净。独立目录解耦。
- **索引由全文派生、app 重建**：`templates.json` 是权威全文源，`index.json`（id+category 瘦身索引）由后端 `write_templates_and_index` 在每次写时重建——不再依赖 python build，且二者永不漂移（唯一写出口）。
- **种子迁移已退役**：曾在首次（无 `~/.tester-app/templates/templates.json`）从 skill 已同步的 `~/.claude/skills/review-reply/data/` 拷三个 json，供老架构迁移用；迁移早已完成，该逻辑会导致任何新装机器只要同步过 review-reply skill 就被埋入真实业务模板（新用户应看到空界面），已删除。现在没有 `templates.json` 就直接建空结构，不再看 skill data。
- **package_map 第一期不在 app 管**：包名↔产品映射沿用现有（拷过来只读），skill 仍读它；产品/映射的增改留作后续。
- **xlsx 仍可批量导入**：保留「从 xlsx 导入」入口（calamine 读，复刻原解析口径），覆盖式灌某产品；日常增删改则在 app 里直接做。

## review-reply skill 改回「模板命中或自拟」，彻底不读 `~/.tester-app/templates/`（本节是对上面那条的部分反转）

- **背景**：224 条模板的匹配库越养越大，匹配阶段本身（判断"值不值得用模板"）变慢；没命中的评论只能标 `unmatched` 交给用户逐条走「AI 单条回复」现生成，来回慢。用户在 `play-console-review-triage` skill（差评巡检，独立项目）里验证过「小模板（2 条）命中就用，没命中就按知识库最小限度自拟 1 条」这套思路又快质量又够，要求把这套思路搬进 review-reply。
- **选择**：review-reply 不再读 `<模板目录>`（`index.json`/`templates.json`/`package_map.json`），改成 2 条内置模板直接写在 SKILL.md 正文里；`reply.rs::run_reply_skill_inner` 不再 `--add-dir` 模板目录，改成给每个 group 塞一个 `app_knowledge` 字段（按 `package_name` 解出的产品知识块全文，复用 `knowledge_for_package`，与「AI 单条回复」同一套知识库路由）。**每条评论必须恰好给 1 条候选**——命中内置模板 `source:"template"`；没命中 `source:"generated"`，自拟要贴内置模板的措辞/长度、不扩写、不加新承诺/新邮箱/促销（比「AI 单条回复」那套更自由的生成标准更保守），≤350 字硬上限、写长了压缩不允许跳过。不再有 `unmatched` 这个终点。
- **`~/.tester-app/templates/` 224 条模板没有被删**：这份数据和「模板管理」页原样保留，只是 review-reply skill 不再是它的消费者——现在唯一还在读它的是 `ReviewPage.vue` 的手动「选模板回复」弹窗（`list_templates`），以及 `product_for_package`（package_map.json 的包名↔产品映射，被知识库路由复用，跟模板全文无关）。两条路径（批量自动回复 vs 手动模板回复）就此彻底解耦，互不影响。
- **为什么不把 2 条模板也塞进 app 管理的模板库**：用户明确要求"不用归入现有模板体系，直接写进 skill 里"——这 2 条模板体量小、通用（不分产品），维护成本上不值得为它们走一遍模板管理的 CRUD/索引流程，硬编码在 SKILL.md 里更直接。
- **自拟不复用 `prompt_config.rs::default_gen()` 那套硬标准**：`default_gen`（AI 单条回复用）鼓励语气丰富、可邀五星、可展开说明，是"认真写一条好回复"的路线；这里的自拟哲学不同——是**模板的影子**，只在没有模板可用时才顶上，措辞长度要贴着模板走，宁可平淡也不能加戏，两套标准分别独立维护、不强求同步。

## 模板库改为中英双源（模板加 lang 字段）

- **背景**：原本模板库约定纯英文源，skill 命中后翻到目标语言；但运营有时想收录一条好的中文回复、或直接写中文模板。
- **可行性关键**：匹配阶段只读索引（id+category，category 本就是中文），**与模板正文语言无关**——所以换/混源语言不影响匹配，只影响"命中后取全文翻译"那一步。
- **选择**：每条模板加 `lang` 字段（`en` / `zh-CN`，serde 缺省 `en`，存量 302 条自动按 en）。skill 命中后据 `lang` 把模板正文翻到回复语言（回复语言==lang 直接用原文）。
- **「添加模板」任意语言都可收**：AI 候选总带中文预览 `text_zh`，所以英文候选存英文模板（lang=en）、其它语言（含中文）用 `text_zh` 存中文模板（lang=zh-CN）。按钮不再按语言禁用。
- **不影响**：索引（不含 lang，匹配不需要）、category、模板管理 CRUD。skill 取全文命令改成同时取 `lang`+`text`。

## Gmail 走 Apps Script 同步到 Sheet，不直连 Gmail OAuth

- **背景**：要在 app 里看多个 Gmail 账号（既有 @inshot.com 域内、也有外部 @gmail.com）的邮件。最初做法是 app 独立 Gmail OAuth（`gmail.rs`，`gmail.readonly` scope，loopback+PKCE）直连拉取。
- **致命问题——7 天过期**：为接外部 @gmail.com 账号，OAuth 同意屏幕从 **Internal** 改成 **External**；External 应用必须处于 Testing 或 Production。停在 **Testing** 状态下，refresh_token **固定 7 天过期**，过期后账号要重新走浏览器授权。
  - 这是绑在**应用发布状态**上的策略，**不绑账号类型**：改成 External 后，**inshot 域内账号也一样 7 天过期**，不豁免（Internal 才豁免，但 Internal 用不了外部账号）。
  - 区分两件事：「加测试用户名单」只解决**准入**（不在名单报 `access_denied`），是一次性配置；7 天过期是**token 续期**问题，名单不受影响、不用重配。
- **为什么不走 Production**：`gmail.readonly` 是 Google **受限（Restricted）** scope（比"敏感"更严），发 Production 需品牌验证 + 每年一次 CASA 第三方安全评估，成本/周期过高。用户**两条路都不接受**（不忍 7 天、不走 Production）。
- **选择**：把"访问 Gmail"从 app 的第三方 OAuth client 整个挪到**账号本人的 Apps Script**：每个 Gmail 账号部署 [gmail-sync.gs](gmail-sync.gs)，定时触发器（每 15 分）用 `GmailApp` 增量拉邮件写入**各自一张 Google Sheet**，表共享给 inshot 账号；app 复用 `sheets.rs`/`auth.rs` 读表（完全不碰 Gmail API）。
- **为什么能消灭 7 天**：Apps Script 触发器以**账号本人**身份运行，授权由 Google 内部托管，不走第三方 OAuth client，不受同意屏幕发布状态影响；app 端读的是 Sheet，用现有 `auth.rs` 的 Sheets 授权（inshot 域内 Internal，本就稳定不过期）。两类账号都免疫 7 天，装一次长期跑。
- **拒绝的方案**：(a) 忍 7 天重授权 — 每账号每周人工点一次，易忘、过期即停同步；(b) 发 Production — 受限 scope 验证 + CASA 太重；(c) 两套 OAuth client（inshot 走 Internal、外部走 External）— 双倍配置和代码复杂度，不值。
- **已定范围（2026-06-17）**：第一阶段**只读同步**（脚本写表 / app 读表 / 回复外跳浏览器手动发，点 Gmail 深链 `#all/<threadId>`）；表**每账号各一张**；**发送回写留第二阶段**（app 写回复+「已确认」列 → 脚本扫已勾选行用 `GmailApp.reply` 代发，**不需要 `gmail.send` scope、不需要 Production**，逐封人工确认=勾选列）。
- **代价**：失实时性（定时同步，可降到每 15 分）；每账号一次性装脚本+授权；正文受单元格 5 万字符限制（HTML 转纯文本、截断）；消费级账号脚本发信配额 ~100/天（只读阶段不涉及）。
- **影响旧代码**：`gmail.rs`（OAuth 账号管理 + `list_messages`/`get_message`）已删除；app 改为读 Sheet，`GmailPage.vue` 完整实现（读表 + 卡片 UI + 详情弹窗 + 已读隐藏 + AI 回复草稿 + 模板回复 + chrome profile 跳转）。

## 模板多语言预翻译（translations 字段 + template-translate skill）

- **背景**：review-reply 命中模板后每次都实时翻译到回复语言，重复、慢、费钱；模板是固定的，没必要每次翻。
- **选择**：翻译从**运行时**挪到**一次性预生成**。每条模板存 `translations`（语言码→译文，22 种 app 原生码 `ar/de/…/zh-rCN/zh-rTW`）+ `src_hash`（翻译当时的源文指纹）。review-reply 命中后把回复语言归一成模板码，命中预存译文**直接用**，漏译/新语言才回退实时翻译。
- **翻译执行 = 轻量直出 + haiku（不走 skill）**：`translate.rs` 直接 `claude --print`，**不 `--add-dir`、prompt 只内联这批模板、要求「不用工具、直接输出 JSON」、从 stdout 解析**，不写文件、不自检。每批 `CHUNK=5` 条、**每批立刻写回盘**（中断只丢这几条）。模型用 `claude-haiku-4-5`（前端 `TRANSLATE_MODEL`）。每条模板自带 `target_langs`，后端按「覆盖 / 只补缺失」精确算要翻什么。
  - **为什么不走 agent/skill**（踩过的坑）：最初做成 `template-translate` skill（agent 模式 + `--add-dir` 模板目录 + Bash 写文件自检）。agent 因 `--add-dir` 自己读了 122KB 的 templates.json、自检失败会重写整份译文，**20 条就烧掉 30% 的 5 小时额度**。翻译是纯文本转换，不需要 agent 的工具/文件/自检——轻量直出省一个数量级。`template-translate` skill（super3hahaha，v0.0.2）已**退役**，`skill_sync` 注册可留可删（留着只是多同步一个不用的 skill）。
  - 反思见 memory `plan-cost-first-and-spike`：定方案要先按成本打分 + 先小规模真跑再铺开。
- **三种场景一套 UI**（模板管理「🌐 补全多语言」+ 每条「重译」）：首次铺底=整产品+全语言；单条重译=该条覆盖（源改了 `src_hash` 不符→stale 高亮提示）；新增语言=只补缺失、追加不覆盖。
- **源语言不进 translations**：源 `en`/`zh-CN`，translations 只存其它语言；`is_source_lang` 判定 `zh-rCN↔zh-CN` 同源，避免把中文源再翻成中文。
- **stale 机制**：改了源文 `text` 没重译 → `src_hash != hash(text)` → UI 标「源已改」。`update_template` 不主动动 `src_hash`，靠它自然变 stale；`list_templates` 返回 `TemplateView`（flatten + `stale`）。
- **xlsx 导入清空译文**：覆盖导入=全新源，`translations` 清空，提示重新补全。

## 可编辑提示词（prompt_config.rs + 设置页「提示词配置」）

- **背景**：app 里 5 处 prompt 全写死在 Rust（reply/analysis/translate）。用户要能在设置里改 prompt，且单条「AI 生成回复」(`build_gen_prompt`) 一直漏注入知识库（只有「🔍 分析」注入了），导致知识配置里的反馈邮箱等用不上。
- **整段完整模板可编辑（最终选定）**：最初做成「只开放纯 prose 规则段、占位符/JSON 锁死」，用户嫌不够灵活，改成**每个 prompt 存完整文本**（含 `{product}`/`{star}` 占位符 + JSON 输出格式），任意改。代价是改坏占位符/JSON 会导致解析失败——明确接受，靠设置页每字段「恢复默认」(`get_default_prompt_config`) 兜底。
  - **不用 `format!`**（占位符运行时才知道）：`render(template, &[(k,v)])` 对每个已知 token 做 `replace("{k}", v)`。JSON 示例里的单括号 `{ "k": ... }` 不构成 `{token}`，不会被误替换——所以模板里 JSON 用**单括号**（不是 format! 的 `{{`）。
  - `load()` 缺失/损坏/字段缺回退 `default_*()`（逐字等于原写死文本），未编辑行为完全不变。存 `~/.tester-app/prompt-config.json`，同 model_config 模式。
- **只开放 3 个回复类**（gen/analysis/mail），翻译类 #4/#5 不开放：翻译模板含语言码/`{tpls_json}`（输出 key 必须一字不差），属解析关键，开放风险大、收益低。
- **独立「Prompt」二级页**：放在 Settings 二级导航（`settings-prompt`，与 `settings-general` 并列），不挤在 General 页里——prompt 模板长，单独成页编辑更清爽。
- **知识库注入对齐**：`generate_single_reply` 现在和 `generate_analysis` 一样按 product（退回 package_name 解析）读知识块注入 `{app_knowledge}`，两个功能行为统一。

## 用例知识库：自由资料库 + 资料↔产品多对多关联

- **选择**：知识库 = 自由资料库（产品/资料自建）+ 每份资料可关联多个产品（多对多，通过每份 md 上的「管理关联」弹窗管理）。一级「知识库」工作区 + 动态二级产品菜单（含「通用」虚拟项）+ 页内动态 tab。
- **本期只做用例消费**：资料库管理 + Generate 勾选偏好传 skill；评论/邮件维现状。
- **偏好走显式传路径**：skill 不再按产品名自动读 `references/`，只认 prompt 里 `Preference files:` 段显式传入的绝对路径；`claude.rs` 的 `run_claude_task` 加 `preference_paths: Vec<String>` 参数，父目录自动加进 `--add-dir`。
- **存储**：`~/.tester-app/knowledge/index.json`（products + docs 含 productIds/scenes）+ `docs/<docId>.md` 扁平存（多对多，不绑产品目录）。
- **「通用」= productIds 为空的资料**：虚拟视图，不入 products 表，不可删。
- **删产品级联解除关联（不删资料）**：`kb_delete_product` 从所有 docs[].productIds 摘除该 id，绝不删资料文件（多对多下删产品连资料一起删会误伤还关联其它产品的资料）。
- **v2 反馈→偏好半自动起草**：编辑器底部「🤖 AI 起草/合并」按钮 → 弹窗两种用法：①传「AI 版 vs 人工版」对比图（选文件或 Ctrl/⌘+V 粘贴截图，粘贴走 `kb_save_temp_image` base64 落盘到 `knowledge/distill-tmp/`）+ 说明谁是谁，AI 对比差异提炼；②**直写模式**——不传图、直接在说明里描述偏好。后端 `kb_ai_distill` 走 `claude --print stream-json`（参考 `reply.rs::generate_single_reply`，**收集最终文本**而非流式发事件；图片靠路径 + `--add-dir` 让 claude 自己读，不解析表格），按 4 件事（反写/分类按 6 骨架分区/归并/不确定留 `<待补>` 禁编造）整理 → 合并进当前 md、新增行标 🆕。产出**填回编辑器当草稿，不自动保存**。
- **distill prompt 走配置、可在设置页改**：prompt 不硬编码，作为 `PromptConfig.kb_distill` 存 `prompt-config.json`，在 `PromptConfigPage.vue` 的 `FIELDS` 里多一个 tab 可整段编辑（占位符 `{note}` `{existing_md}`，render 替换）。对比图路径由后端 `build_distill_note` 拼进 `{note}`。6 个骨架分区（模块划分/业务规则/必测场景/异常边界/隐性需求/跨模块依赖）由模型自行判断产品特定 vs 通用，**不再需要 `is_product` 参数**（已从命令签名移除）。

## Review 模块定时批量拉取 + Telegram 通知（方案 A：前端定时器）

- **背景/详细方案见** `handoff-scheduled-batch-fetch.md`。
- **定时跑在前端，不跑在后端**：App.vue 常驻挂 `setInterval` tick，命中配置时间点就调复制精简出的 `scheduledFetch.ts`（不改 `ReviewPage.vue::handleBatchFetch`）。选它是因为配置（`play-console-multi-config-v1`）和筛选逻辑全在前端，后端 tokio 定时得把整套配置和筛选搬过去，改动面大不值；代价是 app 必须常开（进程活着即可，最小化/关窗都行，`Cmd+Q` 退出则不跑），系统睡眠会错过整点，靠启动/唤醒时的补发兜底（不保证准点）。
- **通知 chat_id 与反馈私聊分开**：`notify.rs` 独立于 `feedback.rs`，各自一个 `~/.tester-app/*.json`；bot_token 可留空复用 feedback 的（同一个 bot，两个 chat）。
- **「新增」判定用 per-app 已通知 id 集合 + diff，不用全量刷屏**：`review-schedule-notified-v1::{pkg}`。首次为某 app 启用时，当前命中的评论静默标记为 baseline（`review-schedule-baseline-done-v1::{pkg}`），不算新增——否则一启用就把近 7 天存量全当"新增"推给用户。集合按当前 API 返回窗口（Play 只返回近 7 天）裁剪，防止长期运行后无限增长。
- **错过补发合并成一条消息，不逐个时间点分别发**：`checkAndFireSchedule()` 一次 tick 里把「今天已过且未触发」的所有时间点收集起来，只跑一次 `runScheduledFetch` + 发一条消息（标「错过补发」），再把这些时间点批量标记已触发——避免合盖过夜醒来后连续收到好几条几乎相同的消息。

## 定时通知从前端定时器改到后端线程（方案 A → 方案 B）

- **起因**：方案 A（App.vue setInterval）实测**做不到后台准点**——电脑没睡、app 进程也在，但 webview 窗口长时间不在前台/被遮挡时，WKWebView 会挂起页面的 JS 定时器，配置 10:10 实际拖到用户切回窗口的 10:31 才触发（见 gotchas.md）。用户要「电脑开着、app 在后台就准点」，方案 A 架构上满足不了。
- **改为方案 B**：定时逻辑整体搬到 Rust（`schedule.rs`），后台 std 线程每 30s tick + `block_on` 跑拉取/发送。原生线程 + Rust 网络栈不受 webview 节流影响，只要进程没被 Cmd+Q 杀就准点。
- **配置镜像（关键）**：定时配置和 Play Console 拉取配置都在 localStorage，后端读不到 → 前端在「保存配置 / 启动 / 切账号」时用 `syncScheduleRuntimeToBackend()` 把「定时配置 + 启用应用及筛选 + 显示名」聚合成 `runtime.json` 推给后端（`save_schedule_runtime`）。后端只信这份镜像，不反查 localStorage。
- **只对当前活跃账号生效**：后端读 `AuthState::active_key()`，与前端 scopedKey 是同一个 key（`UserInfo.id == account_key`），所以后端写的快照 key `{账号}__{包名}` 与 ReviewPage 完全兼容、可互读。切账号后定时对象随之改变，各账号 runtime/fired/notified 按 key 隔离。
- **日期预设在 Rust 按到点时刻重算**（不能提前算死）：`resolve_range` port 自 `batchReplyDates.ts`（本地时区），新增 `chrono` 依赖。
- **旧前端定时器已删**（`scheduleDriver.ts`/`scheduledFetch.ts`）：避免与后端双重发送。`scheduleConfig.ts` 保留作 UI 侧配置真相源。已通知集合/baseline/fired 全从 localStorage 迁到后端文件；后端首跑自动 baseline，不刷屏。
- **仍未解决**：Cmd+Q 完全退出 / 关机期间不跑（进程都没了）——真要那样只能上 OS 级 cron 独立进程（handoff 方案 C），成本过高不做。「电脑开着 app 常驻」这个诉求方案 B 已满足。

## BugPage / mantis.rs：先只做「查看 + 复制」，后来接上自动化（已超越这条决策，见下一节）

- **需求原话**：拉某 app 某版本的 bug 详情给 skill 用，认证方式是 MantisBT 个人 API Token（而非 review-reply 那种共享账号/浏览器登录态）。
- **最初选择只做 app 内查看 + 手动复制**，不落文件、不新建/改动任何 skill：当时这条链路只有「人工看完自己判断怎么喂给 Claude」这一个真实用例。**后来加了「勾选 bug + 选 PRD → 生成风险画像」的自动化链路（见下一节），这条手动复制按钮已删除**——具体的 skill 需求出现了，不再是过度设计。
- **配置不按账号隔离**：`mantis-config.json` 是全局唯一一份（同 `model-config.json`/`notify.json` 的模式）。Mantis 账号体系和本工具的 Google 多账号登录是两套独立的东西，没有理由绑定。
- **版本筛选在后端做，不在前端**：MantisBT REST API（`GET /api/rest/issues`）只支持 `project_id` 维度的服务端筛选，没有按版本筛的查询参数（核对过官方 `mantisbt_openapi.yaml`，`/api/rest/projects/{id}/versions` 单独是一个接口，issue 列表里只能拿到 `version.name` 字段）。所以 `list_mantis_issues` 翻页拉该项目全量 issue 后在 Rust 侧按 `version.name`（trim + 小写）本地比对，`version_name` 传空串＝不过滤（列出该项目全部）。
- **响应体用 `serde_json::Value` 防御式解析，不建强类型 struct 对应 Mantis schema**：Mantis 不同大版本/插件配置字段会有出入（比如自定义字段、`notes` 是否内嵌在 issue 详情里），用 `.get("field")` 链 + 缺省空串／`unwrap_or_default()` 比强 struct 更抗变动，代价是 Rust 侧拿不到编译期字段校验，可接受。
- **列表/详情两段式请求**：`list_mantis_issues` 只回精简摘要（够列表展示），点开某条才 `get_mantis_issue` 单独拉 `description`/`steps_to_reproduce`/`notes` 等重字段——避免为一次列表把所有 issue 的长文本和历史备注都拉下来。

## BugPage 勾选 bug + PRD → prd-risk-profiler 沉淀：只负责「正确调用」，不重新实现沉淀逻辑

- **需求**：在 BugPage 勾选某版本下的一批 bug + 配一份 PRD（Slides），一键跑 `prd-risk-profiler` skill 的「沉淀模式」，更新它自己的知识库（`references/risk-taxonomy.md` 通用层 + `references/apps/<APP名>.md` 专属层，不存在就照 `_TEMPLATE.md` 新建）。
- **`prd_risk.rs` 不解析/不生成这两份 md**：沉淀模式的"读 PRD 提炼变更清单→和 bug 报告做证据映射→归类通用/专属→更新对应文件"这套逻辑已经完整写在 SKILL.md 里，Rust 侧重新实现一遍既是重复劳动，又容易和 skill 自己的分类规则（置信度、跨 APP 强度判定等）跑偏。`run_prd_risk_profiler` 只做三件事：把勾选 bug 的详情拼成一份文本落盘、把 PRD 导出成逐页 PNG、拼对 `/prd-risk-profiler` 的 prompt 和 `--add-dir` 权限——文件的实际读写完全交给跑在 `bypassPermissions` 下的 claude 子进程自己完成。
- **`--add-dir` 显式加了 skill 自身目录**（`~/.claude/skills/prd-risk-profiler`）：这是本仓库第一次让 skill 反过来写自己的安装目录（之前所有 skill 调用都只写外部数据目录，如 `~/.tester-app/reviews`），不确定 `bypassPermissions` 是否已经隐含了对 skill 自身目录的写权限，防御性地显式加上更保险，无副作用。
- **PRD 选择器维持轻量**：Slides 只列文件名单选一个，不做页码/缩略图，`export_slides_pdf` 的 `pages` 传空数组就是“导出全篇”；本地图片只展示文件名标签，不在弹窗里生成缩略图，避免大量长截图撑高弹窗。
- **两条 prd-risk-profiler 链路的本地图片共用一个选择器，且不新增后端入参**：`PrdImagePicker.vue` 统一多选、继续添加、去重、逐张移除和清空，避免 BugPage 与 SupplementPage 后续行为分叉。Slides 最终也会导出为图片，本地图片与其语义、目录授权和 CLI `--image` 传递方式完全相同；两页都把 Slides 导出结果放前、本地图片放后合并进现有 `prd_image_paths`。HTML 继续保留独立 `html_path`，因为它还需要走 `extract_html.py` 提取链路。
- **模型回退到 `model_config::load().testcase`**：最初照抄 `reply.rs` 的 `--model` 传参写法时漏掉了空值回退，导致 `model` 为 `None` 时完全不传 `--model`，claude CLI 会退回它自己全局配置（`~/.claude/settings.json` 的 `model`）——这个值和 app 设置页「模型配置」完全脱节，换台机器或用户改了自己的 CLI 默认模型就会跟着变。修正为跟 `kb_ai_distill` 一样，空值时回退读 `testcase` 字段：PRD 风险画像和 test-case-generator 一样都是 skill 依赖类功能，复用同一个配置项，不新增一个专属字段。
- **KnowledgeBasePage 新增「PRD 风险画像」视图，直接读写 skill 目录原文件、不做另一份拷贝**：用户明确要求"能预览和修改"，但这两份 md 的权威副本就是 skill 自己的 `references/*.md`——如果 tester-app 自己的知识库（`~/.tester-app/knowledge/`）另存一份，等于引入两份数据源的同步问题（skill 跑沉淀时更新哪一份？两边不一致算谁的？）。所以 `kb_list_skill_risk_docs`/`kb_read_skill_doc`/`kb_save_skill_doc` 直接对着 `~/.claude/skills/prd-risk-profiler/references/` 操作，不建 `KbDoc` 索引，也不允许在这个视图里新建/删除文件（新建是 skill 沉淀时的副作用，人在 app 里手工建一份空文件没有意义）。

## SupplementPage（复用模式）：另开一条独立链路，不并进 BugPage 的沉淀模式

- **APP 界面简称与风险知识库文件名分离，映射必须是用户数据**：补充测试点和风险沉淀页面沿用团队日常简称及历史目录名（例如 `VTM`），但传给 `prd-risk-profiler` 的知识库标识必须稳定。映射持久化到 `~/.tester-app/prd-risk-app-mappings.json`，在 SupplementPage 的「管理知识库映射」里增删改；目标文件允许暂时不存在，解决“先生成补充测试点、后沉淀知识库”时无法靠扫描现有文件匹配的问题。两条链路统一经 `prd_app::knowledge_app_name` 读取这份配置，并在 prompt 写入精确路径；未配置的 APP 才按同名文件查找。首次无配置文件时带一条旧版迁移数据 `VTM → Video to MP3 Android`，保存后完全以用户配置为准，不再为新增 APP 改代码。
- **需求**：只给一份新 PRD（没有 bug 报告），调 `prd-risk-profiler` skill 的「复用模式」产出《风险分析报告》+《补充测试点》清单，在 app 里做成可勾选/编辑/保存、按 App→版本管理的界面。这是与 BugPage 现有链路（沉淀模式：勾 bug + PRD → 更新 skill 自己的知识库）**性质不同的另一条路径**：输入不同（不需要 bug）、产出不同（skill 自己的知识库文件 vs. 两份独立的分析报告文件）、消费方式不同（更新知识库 vs. 人工勾选清单），所以做成独立的 `prd_supplement.rs` + `SupplementPage.vue`，不往 `prd_risk.rs`/`BugPage.vue` 里加分支。
- **调用时用 prompt 显式覆盖 skill 默认的输出路径，不改 SKILL.md**：SKILL.md 复用模式那一节写的是保存到 `/mnt/user-data/outputs/`（云端沙盒路径，本地 CLI 场景不存在），文件名也是 `<APP名>_<版本号>_风险分析.md` 这种带前缀的命名。调用时的 prompt 里直接告诉 claude"这次请保存到 <本地绝对路径>，文件名固定为「风险分析.md」「补充测试点.md」"，覆盖默认建议。选择改 prompt 而不是改 SKILL.md 本身：SKILL.md 是 GitHub 上的共享 skill 源码，本地改了会被 `skill_sync` 下次热更新直接覆盖冲掉；且沿用现有 `prd_risk.rs` 的"只负责正确调用，不重新实现 skill 逻辑"的原则——只是把"调用时到底传什么参数"的范围也扩大到"输出到哪"。生成成功后额外校验这两个约定路径下的文件确实存在，不存在直接报错（防止 skill 没听懂指示、还是写去了默认路径，静默丢数据）。
- **存储：按 App → 版本 → 生成时间戳三层目录，允许同版本多次生成、不覆盖旧的**：用户明确要"可能会生成很多个补充测试点文档"的管理诉求（比如 PRD 中途改过、想再跑一次看看风险变化），所以每次生成落一个新的时间戳子目录，旧记录保留，前端列表里按时间倒序展示、用户手动删除不需要的。这与《风险分析报告》《补充测试点》一起打包在同一个生成目录下——**两者是文档级关联**（同一次生成产出的一对文件），不做逐条测试点↔分析行的精确映射：skill 产出补充测试点时已经把"风险类别/依据来源/置信度"等字段从建议测试重点里剥掉了（见 SKILL.md 复用模式第 5 步），字段本身不保留可追溯的行 ID，做精确映射要么要求 skill 额外产出结构化索引（增加复杂度和出错面），要么靠文本相似度匹配（脆弱、不可靠）。前端"查看风险报告"就是展开同一目录下的《风险分析.md》整篇只读渲染，成本低、够用。
- **补充测试点.md 既是展示格式也是存储格式，不引入额外的 JSON 状态文件**：skill 产出的复选框清单（`**模块**` 加粗标题 + `- [ ]` 条目）本身就是可读写的复选框语法，前端解析成 `{modules:[{name, items:[{text, checked}]}]}` 结构渲染成可勾选/编辑的表单，保存时把结构重新序列化回同样格式的 md 直接覆盖原文件——单一数据源，不用维护"md 是显示层、JSON 是数据层"两份互相同步的状态。代价是解析格式绑定 skill 当前产出的固定结构（模块加粗标题 + 复选框列表），SKILL.md 改了格式这边解析会跟着失效，可接受（skill 这一段格式约定写得很死，属于稳定契约）。
- **勾选/编辑保存直接覆盖，不留 AI 原始版本对比**：这和 `testcase-eval-visual-report` skill 的"评估 AI 用例准确率"场景不同——这里的补充测试点清单是给测试人员自己勾选确认用的工作清单，不是要拿去评估 AI 生成质量，所以不需要额外维护一份"AI 原始生成快照"来支持后续 diff。用户确认过如果以后真需要评估准确率，走现成的 testcase-eval-visual-report 更合适，不必在这里预先设计。

## Batch Reply 与 Play Console 打通：共享评论数据层 + 共用一份拉取配置

- **背景**：两页原本各自 `list_play_reviews` 拉一次、各存各的内存、各写各的过滤，导致同一条评论在两页是两个不同对象：在 A 页回复了，B 页毫无感知仍列为「未回复」；两页的评论集合也可能对不上（Batch Reply 硬编码「只看未回复」、没有 replyState 维度，配置还是另一份）。用户要求两页展示**同一批评论**、且任一页回复后另一页立刻不再展示这条。
- **去掉 Batch Reply 的独立配置**（`batch-reply-multi-config-v3` + `BatchReplyConfigPage.vue` 一起删除），改用 Play Console 那份 `play-console-multi-config-v1`：两页要展示同一批评论，配置就必须是同一份，留两份必然再次跑偏（删除前两份的 `normalizeConfig` 已经在 `custom` 预设的处理上不一致了）。**replyState 也一起套用**（不是硬编码 ABSENT）：配置选「回复后又更新」时，那些评论确实需要重新回一次，Batch Reply 把它们纳入候选是合理的，也让两页口径完全一致。
- **共享的是内存对象，不只是「已回复 id 黑名单」**：新增 `utils/reviewsStore.ts`，同一账号+包名只有一份响应式数组，两页拿到同一批对象引用；`markReplied()` 原地改 `developer_reply` + 落盘，另一页的过滤 computed 自动重算就把这条剔除了。轻量方案（提交后广播一个 id 让另一页自行过滤）只能同步「已回复」这一个信号，评论集合本身仍是各拉各的、对不齐，解决不了需求的前半截。
- **不需要为「每天累积不遗漏」另做缓存**：Play 的 reviews API 本身只回最近约 7 天的全量评论，两页都是拉全量后本地按日期窗口 + replyState 过滤——只要 replyState 选「无回复」，昨天没回的今天自然还在列表里。所谓「每天缓存累积」是这个口径的自然结果，`reviews-cache/` 快照的作用是免重拉，不承担累积逻辑。**（2026-09-21 修正：这条当时写的「留住 7 天窗口外的旧评论」与代码不符 —— `upsert`/`save_snapshot` 都是覆盖写，超窗口的评论会被抹掉；长假场景下这是真问题，已改成累积，见下面「评论快照改为累积归档」。）**
- **定时「批量生成回复」走前端触发，不在 Rust 里重做一遍生成**：`schedule.rs` 到点只 emit `schedule-batch-generate`，由常驻挂载（v-show，不要求可见）的 BatchReplyPage 复用现有 `generateReplies()` 跑完再 invoke `notify_batch_reply_generated` 推 Telegram。这样定时跑的和手动点按钮的是**同一条代码路径**，行为不会分叉；后端方案（Rust 侧自己 spawn claude + 新造一套草稿持久化格式）能力上可行但要多维护一套落盘格式和与手动生成的并发互斥，收益不抵成本。代价：app 进程被完全退出时不会生成——但这与整个定时通知功能的前提一致（定时线程本就跑在 app 进程里）。
- **只生成草稿、不自动提交**：AI 自拟的回复直接发到 Play 商店不可撤回，保留人工核对这一步；对应地「一键提交全部」放宽为「有内容即可提交」（用户明确要求），自拟标黄提示仍在，但不再挡住按钮。

## 提交成功后立即从候选列表摘除，不做同会话内的临时保留

- **背景**：`syncCandidates` 最初有个「贴心」设计——提交成功的候选（`status:"done"`）哪怕已经不在 `visible`（未回复）列表里，只要 app 进程没重启、这个 Candidate 对象还在内存里，就继续显示，带「✓ 已回复」沉在列表末尾，作为「刚刚提交成功了」的确认。结果是：只要进程不重启（比如长假期间电脑常开配合定时批量生成），这个「确认」会一直挂着，跨天甚至挂一整个假期，用户看到的是「昨天已经回复的评论」还杵在本该只放未回复内容的页面里，容易误以为是 bug；而进程一重启（`g.candidates` 从空数组重建），因为已回复不在 `visible` 里，又会一声不响地消失——同一条数据在「重启前」「重启后」表现不一致。
- **用户明确要求**：Batch Reply 页面只应该展示未回复的内容，不管进程重不重启，提交成功后都应该立刻消失，不要有这层「确认」。
- **实现**：`syncCandidates` 去掉了 `for (const c of g.candidates) if (c.status==="done" && !visibleIds.has(...)) next.push(c)` 这段retention 逻辑；`submitCandidate` 提交成功后直接 `g.candidates.splice(idx,1)` 同步摘除（不等 `markReplied` 之后共享缓存的响应式更新才消失——那样中间会有一帧渲染出「✓ 已回复」）。
- **副作用与对应处理**：原来「本次已提交 N 条」的 `totalDone` 是从 `g.candidates.filter(status==="done")` 数出来的，候选一摘除这个数会归零、统计失效。改成独立的 `totalDoneThisSession` ref，在 `submitCandidate` 成功分支里自增，不依赖候选数组还留没留着这条——这样"本次已提交"的累计数还能正常显示。

## 已生成未提交的草稿加一层 localStorage 持久化

- **背景**：用户长假期间（如国庆 7 天）会让电脑常开、app 进程不退出，好让定时线程每天正常拉评论 + 自动批量生成草稿，回来再统一核对提交。但草稿此前完全是 `BatchReplyPage.vue` 组件内存态（`groups.value[].candidates`），一旦这几天里进程被系统更新/崩溃重启过一次，攒的草稿会全部清零，得重新调一遍 API 生成，白花钱。
- **选择**：新增 `draftsStore.ts`，草稿落 localStorage（按账号分区，不分包名），`syncCandidates` 建新候选时先查有没有对应 review_id 的持久化草稿、有就回填，不用重新生成。
- **为什么是 localStorage 不是磁盘文件（Tauri command）**：草稿是文本，量级和 `manual-ids`/`favorites` 这些已有的 localStorage 存储相当，没必要新增 Rust command + 前后端联调；且这只是「进程重启兜底」，不是核心数据源，出故障影响可控。
- **口径与评论快照一致——按当次结果整体覆盖，不做实时逐字保存**：`mergeDrafts()` 只在每轮 `generateReplies()` 结束后调用一次，把这一轮结果（含未匹配/异常的）整体合并写入；提交成功后 `removeDraft()` 清掉对应条目，避免堆积、也避免评论「回复后又更新」再次出现时被过期草稿污染。代价：生成后到提交前如果手动改了文案，这层持久化保存的还是「生成时那版」，重启会丢最新的手改内容——可接受，这只是防「一整批重新生成」的兜底，不是逐字段自动保存。
- **与「定时批量生成走前端触发、不在 Rust 重做一遍」（上面那条）不冲突**：那条决策是关于「生成逻辑」该在哪层跑（前端复用 `generateReplies()`，不在 Rust 里重新实现一遍去 spawn claude），这条是关于「生成完的结果要不要多一层持久化」，是生成之后的独立环节，没有引入新的生成路径或并发互斥问题。
- **日期窗口只管新候选/新生成，不隐藏已生成草稿（2026-10-12 修正）**：动态预设「自上一个工作日」在周一会变成周五→周一；原实现先按当前日期过滤评论，再从其中回填草稿，导致假期每天生成并持久化的 10.1–10.8 草稿到 10.12 仍在 localStorage 却完全不可见。Batch Reply 现在把「当前筛选命中的评论」与「已有未提交草稿对应的评论」合并展示；`buildSkillGroups()` 仍显式检查当前日期范围，历史草稿只供核对/提交，不会被再次送去生成。已读、回复状态、星级和启用 App 的限制不变。

## 评论「已读」标记：本地视图状态，不进评论快照

- **动机**：只有「回复」能让评论离开「无回复」视图，那些看过就行、不打算回复的评论（典型是 4★ 好评）会永远占着 Play Console 页和 Batch Reply 页的列表。「已读」给这类评论一个终结状态。
- **为什么不进评论快照（`reviews-cache/*.json`）**：`reviewsStore.upsert()` 每次拉取都用 API 返回的字段原地覆盖，自定义字段活不过一次刷新；后端 `reviews.rs` 和定时线程也写同一份文件，加字段要前后端一起动。所以另起一张 localStorage 表（`review-read-v1`，scopedKey 按账号隔离，键 review_id 跨 app 共用），只在前端过滤时消费。
- **模块级共享响应式，不是每页各存一份**：收藏的 `favIds` 是每个页面各自的 `ref<Set>`（各页只读自己的）；已读要同时驱动 ReviewPage 的 `filtered` 和 BatchReplyPage 的 `visibleByPkg`，所以 `readMarks` 做成模块级 ref —— 任一页标记，另一页的 computed 立刻重算，与 `markReplied` 后两页同步消失是同一种机制。
- **撤销不另建栈**：「上一条」直接取表里 `at` 最大的那条。栈要另外持久化、还要处理与「已读视图里逐条标回未读」的一致性；取 max 天然跨会话有效、可连点连撤，实现和心智都更省。
- **隐藏范围 = 全部筛选（用户定）**：不是只在「无回复」下隐藏。已读表达的是「这条我处理完了」，切到「已回复/回复后又更新」也不该再冒出来；要看就切「只看已读」视图。
- **改评/追评后保持已读（用户定）**：不按 `user_comment_ts` 变新自动复活。自动复活会让「我明明处理过」的评论反复回来，与这个功能要解决的问题相反；真要留意变化的场景由定时 Telegram 通知负责（它只看新增，不读已读表）。
- **30 天自动清理**：Play 评论 API 只回最近 ~7 天，更早的标记对应的评论早就不在任何列表里，留着只让这张表无限膨胀。阈值远大于 7 天，撤销/查看已读不会被误清。
- **写失败不动视图**：`saveMapSafe` 返回 false（损坏保护 / 配额满）时保持评论在列表里，原因走各页已有的 errorMsg/overallError banner —— 与收藏同策略，避免「UI 里消失了但磁盘没记，重启又回来」。

## 评论快照改为累积归档（不再每次覆盖）

- **动机**：用户要放超过 7 天的长假（电脑不关、app 挂着、定时线程每天拉取 + 推 Telegram），回来希望在 app 里看到这 10 天的全部评论。实际做不到：Google 的 reviews API 只返回最近约 7 天，而前端 `upsert()` 会把「本次没返回的」从数组里删掉、后端 `schedule::save_snapshot` 整份覆盖写 —— 假期头几天的评论会被静默抹掉，Telegram 报告又默认只列 5 条摘要（`max_items_in_msg`），等于没有任何地方留下这批数据。
- **合并写放在 `save_reviews_snapshot`（后端）**：前端 `writeSnapshot` 和后端定时线程 `schedule::save_snapshot` 都调这个命令 —— 合并逻辑写在这一层，两条写路径自动都是累积的，不会一条累积一条覆盖。前端 `upsert` 做同口径的内存侧合并（否则页面上要等重启读快照才看得到）。
- **保留 180 天**：覆盖任何假期，又能把文件压在几 MB（每 app 每 7 天约 300 条 ≈ 200KB）。前后端各有一个常量（`RETAIN_DAYS` / `SNAPSHOT_RETAIN_DAYS`），改的时候要一起改，否则会出现「页面上有、重启后没了」。
- **看和回都解决了**：一开始判断「超窗口大概率回不了、只能去 Console 网页」，据此打算做跳转兜底；用户当场在收藏评论页实测推翻了这个判断（2026-09-21）——**7 天窗口只卡 reviews.list，不卡 reviews.reply**，手上有 reviewId 就能回。所以累积下来的旧评论在 app 里照常 AI 回复 / 模板回复 / 一键提交，**兜底功能不做**，超窗口评论在 UI 上与普通评论完全一致（不加标记、不拦截提交）。详见 gotchas.md。
- **日期下限跟着放宽**：`minSelectableDate` 原本锁死 7 天前，累积后必须放宽到本地最早那条评论，否则攒下来的评论永远筛不出来；另加一个「本地全部（自 YYYY-MM-DD）」预设按钮，长假回来一键拉到最早。
- **Play Console 批量视图不再按 Config 日期提前裁剪（2026-10-12 修正）**：原先 `restoreBatch` / `handleBatchFetch` 先按各 App 的动态日期预设裁掉评论，之后批量分支的 `filtered` 又不看页面日期，造成页面明明显示 `09-27 → 10-12`，实际仍只有 Config「自上一个工作日」的 `10-09 → 10-12`，连「本地全部」也是无效按钮。现在批量视图先合并启用 App 的全部本地快照，只把 App 范围和每 App 星级交给 Config；日期、回复状态、已读统一在页面显示层实时筛选。Config 日期继续服务定时巡检和 Batch Reply 新候选/新生成，不再限制 Play Console 的历史浏览。
- **`markReplied` 改合并写（500ms debounce）**：快照涨到几 MB 后，「一键提交全部」逐条整份读-改-写会明显拖慢提交。代价是最后一次写落盘前进程被杀会丢几条本地回复状态 —— 无害，回复在 Play 侧已生效，下次拉取带回来。

## 收藏标签：邮件 → app 靠邮件源上的直接字段，不走模板链（2026-09-24）

- 邮件本身没有 app 信息。可选路径：邮件源 → 邮件模板产品 → GP 模板产品 → 包名。**没采用**：两套模板库（`templates/` 与 `email-templates/`）产品名只是大小写不同的「约定」，改个名就断；邮件源可以不配模板；「纯生成」app（product=null，如 Video Player）根本没有产品可对。
- 采用：邮件源加 `appPkg`，模板链只用来**首次自动推断**（undefined 才推），之后以用户手选为准。
- 收藏邮件不快照 appPkg，实时按 `_sourceKey` 查源 —— 用户改关联后老收藏立即跟着变。
- **标签名按范围交集判重（2026-10-12 修正）**：File Manager 与其他 app 的私有标签可以同名；只有两个标签同名且适用 app 有交集时才拦截。空范围表示通用，因此与任何 app 都有交集。新建、改名、修改适用范围都用同一口径，防止通过后两条路径制造同 app 下的重名。

## 2026-09-28：CLI 引擎按全局配置切换

- 用户本次明确要求全局切换，替代历史「只接直出、skill 固定 Claude」方案；所有 AI 入口统一读 `cli_engine`，默认 Claude 保持兼容。以独立 Codex 适配器和提前返回接入，不重写 Claude 执行器。
- 两引擎共用现有 skill 指令与资源。Codex 显式内联 SKILL.md 和资源根目录，避免再维护一套业务规则。
- 一次任务持有配置快照，多批翻译不能中途切引擎；会话 ID 带 Codex 前缀，跨引擎续聊报错并要求新建生成。
- `login status` 是登录态来源，避免猜测 auth.json 的存储方式；Codex 最终文本使用独立输出文件，JSONL 只用于进度和 session ID。

- Codex 模型选择使用 CLI 的 `model/list` 协议实时发现，而不硬编码名称或读取内部 models_cache.json；按返回清单分页、隐藏模型过滤，获取失败保留用户已有配置。
