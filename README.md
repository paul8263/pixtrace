# PixTrace（图迹）

本地 AI 生成图像浏览器。技术栈：Tauri 2 + Vue 3 + TypeScript + Vite + Rust + SQLite/FTS5。

## 功能特性

### 浏览与详情

- 递归扫描工作目录，支持 PNG / JPEG / WebP；网格行虚拟化与分页加载，索引期间可继续浏览与检索。
- 网格缩略图显示比例可调：右下角拖动杆或 `Ctrl` + 滚轮，双击恢复默认并自动保存。
- 详情页支持滚轮缩放、拖拽平移、适应窗口与 1:1。
- 底部胶片条可在当前结果集中切换图片，支持滚轮横向浏览；可拖动上边缘调整高度，缩略图同步缩放，双击恢复默认并自动保存。
- 详情检查器展示正负提示词、参数、工作流与文件信息；提示词与参数项均可点击加入字段搜索。
- 提示词按分词切分并高亮：悬停强调词块，点击加入正向搜索 chip，`Ctrl` + 点击加入负向 chip。
- 超大提示词与 JSON 分块展示：提示词前 20,000 字符、原始文本前 200,000 字符、JSON 树按深度与节点数截断；切换图片会取消未完成的加载。

### 元数据与工作流

- 解析 PNG `tEXt` / `zTXt` / `iTXt`、JPEG EXIF / XMP、WebP EXIF / XMP，并读取 `IHDR` / JPEG SOF / WebP VP8X 等尺寸信息。
- 支持 A1111 `parameters`、ComfyUI API `prompt` / UI `workflow`、InvokeAI `invokeai_metadata`、NovelAI `Comment` / `Description` 等常见元数据；无内嵌元数据时可回退到同名 `.txt` 伴生文件。
- 提取正负提示词、模型、LoRA、采样器、步数、CFG、种子与分辨率；正负分支通过采样器反向遍历与正向闭包剔除。
- 工作流以节点连线图展示：节点按类别着色，端口之间用彩色贝塞尔曲线连接；支持滚轮缩放、拖拽平移、适应窗口与 1:1。
- 可切换 JSON 树查看层级结构，或原始文本查看未解析的 JSON。
- `pixtrace://` 自定义协议按 `image_id` 安全读取工作目录内图片与缩略图，并提供协议自检图。
- 详情页文件信息显示元数据来源（PNG 文本块、JPEG/WebP EXIF / XMP、`.txt` 伴生文件）。

### 检索与筛选

- 中英文分词：英文按词切分并保留下划线，中文 / 日文 / 韩文使用 `jieba-rs`。
- SQLite FTS5 倒排索引与 BM25 相关度排序；索引与查询共用同一套分词。
- 检索语法：空格分隔为 AND，`"短语"` 精确匹配，`-词` 排除，例如 `masterpiece "red dress" -lowres`。
- 字段检索：`model:`、`sampler:`、`lora:`、`seed:`、`steps:`、`cfg:`、`rating:`、`date:`、`size:`、`format:`、`status:`、`has:`；支持比较与区间，如 `steps:>=20`、`cfg:5..8`、`size:>=1024x1024`、`rating:unrated`。
- 词块搜索框：空格提交词块，悬停显示删除按钮，点击词块可内联编辑；输入框为空时按 `Backspace` / `Delete` 先选中最后一个词块，再次按下删除该词块；粘贴检索式自动拆分；输入字段前缀时提供补全。
- 输入普通提示词前缀时自动提示工作区中已存在的提示词，`Tab` 补全；字段前缀仍优先提供字段值补全。
- 侧栏支持模型、采样器、LoRA、格式、解析状态、日期、分辨率、步数、CFG、工作流和评级筛选，可与字段检索组合。
- 非法字段或区间会降级为普通关键词并显示搜索提示，不阻塞查询。
- 排序支持相关度、最新、路径与评级。
- 搜索框 280ms 防抖，回车立即检索，`Esc` 或清除按钮重置，`Ctrl+F` 聚焦搜索框。
- 提示词分析：词云与评分洞察合并为一个页面，共用显示数量、最小出现次数和常见词过滤；词云点击加入正向 chip，`Ctrl` + 点击加入负向 chip；洞察表支持按出现次数、平均分或贝叶斯平均分排序；点击“查看图片”后，网格页头可返回提示词分析并保留上次标签与排序。
- 索引期间可浏览与检索，索引完成后自动刷新结果；筛选选项随索引更新。

### 评级、分组与对比

- 1–5 星评级：网格悬停星级、详情星级或数字键 `1`–`5`；点击当前星级清除评级。
- 评级乐观更新，写入失败时回滚并在图库顶部提示。
- 评级按相对路径关联，文件删除后保留、恢复后重新生效；评级变化先追加 `.pixtrace/ratings.journal`，空闲约 30 秒或累计 512 条后压缩进 `.pixtrace/ratings.json`，切换目录或退出时立即压缩，索引库删除后可自动恢复。
- 同提示词分组：按规范化正面提示词哈希聚合，支持按数量 / 最近排序、仅多 seed 筛选、组内网格浏览并显示 seed、组内提示词上下文栏、按评分与 seed 多样性推荐对比。
- 标签与收藏：自定义彩色标签，支持单张 / 批量添加移除、按标签“任一 / 全部”筛选；收藏可一键筛选。
- 相册与智能相册：手动维护相册成员；把当前查询与筛选保存为保存搜索，或固定到侧栏作为动态智能相册；支持应用内修改名称与关联提示词。
- 搜索历史按工作区记录最近搜索，可从侧栏快速重新应用。
- 重复与相似检测：blake3 精确重复、dHash 近似重复；支持阈值调整、建议保留、人工指定保留项、多选、对比、导出和批量删除。
- 统计与洞察：评级分布、模型 / 采样器 / 格式占比、存储占用、文件修改时间热力图、步数 / CFG / seed 与评分分布；点击图表项可下钻筛选，下钻后的网格可返回统计，统计页也可返回进入前的筛选结果。
- 提示词分析：按正面提示词统计图片数、已评级数、平均分与贝叶斯平均分，与词云共用分析设置；支持排序，点击词条加入搜索 chip，`Ctrl` + 点击排除。
- 标签、收藏、相册与保存搜索写入 `.pixtrace/tags.json`、`collections.json`、`searches.json`，删除索引库后可自动恢复。
- 多选后支持批量评级、标签、收藏、相册、移动、重命名、导出和删除；全选按查询条件在服务端执行，不一次性拉取全部图片 ID。
- 批量任务显示进度并可取消；评级、标签、收藏、相册、移动、重命名和回收站删除支持最近一次撤销，永久删除不可撤销。
- 网格可勾选 2–4 张图像进入全屏对比；对比视图支持同步缩放与平移、同步开关、重置视图；并排模式在 100% 比例下也可拖动调整位置。
- 对比模式支持并排、叠加擦除、闪烁与像素差异图；并排布局可切换自动、横排、2×2、竖排，3–4 张时可指定基准 A / 对比 B。
- 叠加、闪烁与差异模式默认收起参数差异栏以扩大图片区域，可在模式栏展开；展开时仅显示基准 A / 对比 B，并排模式显示全部选中图片。截断的图片名称支持悬浮查看全名。
- 叠加、闪烁与差异模式默认“适应宽度”，可切换“适应窗口”；滚轮缩放后可自由左右拖动，不受图片范围限制。
- 差异图在后台计算并缓存，越亮表示差异越大；宽高比不同时拉伸对齐并提示。
- 参数差异表可拖动调整高度，按归一化值高亮提示词、模型、采样器、步数、CFG、种子、分辨率与 LoRA 差异；支持展开长提示词与一键复制差异。
- 从提示词分组进入对比时，按评分、分辨率与 seed 多样性推荐最多 4 张。

### 索引、监听与缓存

- 工作目录内 SQLite 索引 `.pixtrace/index.db`，包含 FTS5 表。
- 后台索引队列：批量事务、进度事件、取消与单文件失败隔离。
- 增量对账：新增、修改、删除、恢复；`parser_version` 变更触发重新解析。
- 文件监听默认开启，递归监听工作目录，约 2 秒防抖后增量扫描；过滤 `.pixtrace` 与不支持的扩展名。
- 支持手动“重新扫描目录”和“重建提示词索引”。
- 按需生成 WebP 缩略图并缓存到 `.pixtrace/cache/thumbs`；默认 2GB 上限，按最近使用时间 LRU 清理。
- 设置页可查看缓存占用、修改上限、清理缓存。
- 工作目录锁 `.pixtrace/workspace.lock`，同一目录禁止多实例同时写入；网络路径与只读目录给出降级提示，便携模式不可写时回退到临时目录。

### 文件管理与设置

- 网格支持全选 / 全不选 / 反选，作用于当前搜索结果的全部图片；`Ctrl` / `Cmd` + 点击图片等同于勾选复选框；支持批量删除，对比仅在选中 2–4 张时可用。
- 支持单张或多选导出：选择目标目录，保持原分辨率或按 10–100% 缩小；导出时重新编码并清除提示词、工作流等内嵌元数据，保留相对目录结构且不覆盖原图。
- 导出时可选择额外生成独立的 JSON / CSV 元数据清单；图片本身仍保持无元数据。支持按当前搜索结果直接导出清单。
- 详情页“复制…”菜单可复制 A1111 参数、种子、LoRA 列表、工作流 JSON、API prompt，也可复制图片到剪贴板或在资源管理器中定位。
- 选中 2–24 张图片可生成 PNG 联系表（缩略图网格），便于快速回顾、分享与归档。
- 网格与对比视图均可右键删除图片；删除确认默认“移到回收站”，也可选择“永久删除”。
- 右键点击已选中的图片时，右键菜单的收藏、标签、相册、导出和删除作用于当前多选；右键未选中的图片会将选择切换为该图片。
- 对比视图删除后自动移出对比；双图对比删除一幅后自动进入剩余图片详情。
- 设置面板：工作目录信息、扫描 / 重建、文件监听开关、缓存统计与清理、数据与日志位置。
- 最近工作区列表：启动页直接打开，支持固定 / 取消固定、移除和失效路径提示；每个工作区分别记住排序、筛选、侧栏与详情面板宽度、胶片条高度和网格显示比例。
- 状态栏“关于”显示应用图标、名称、版本、作者与联系方式。
- 三栏应用外壳、欢迎页、目录信息与协议自检。

### 分发与发布

- 安装版 / 便携版运行模式判定与数据目录抽象。
- NSIS / MSI 安装包与便携版 zip；便携启动脚本检测 WebView2，完整版可内置固定运行时。
- 发布产物 SHA-256 校验、Windows Authenticode 签名脚本与 GitHub Actions 构建产物上传。
- 用户指南 `docs/USER_GUIDE.md`。

### 工程质量与性能

- Rust 单元 / 集成测试覆盖元数据解析、索引、检索、评级、缓存与工作目录锁。
- GitHub Actions CI 自动执行前端构建、Rust 检查与测试，并上传构建产物。
- 本地合成 10,003 张图像：打开后约 0.6 秒出现首批缩略图，后台索引约 3 秒内完成。
- 10 万张 tiny PNG：目录扫描 0.7s、后台索引约 39s（100,003 张，0 失败）、搜索 2–33ms、进程内存约 76MB、索引约 129MB。
- 5 万行检索（含评级排序）release 模式性能回归：P95 约 102ms。

## 开发

要求：Node.js 20+、Rust 1.77+、Windows 10/11（首版目标平台）。

```bash
npm install
npm run tauri:dev
```

生成用于手动验收的样例工作目录（含 SD1.5 / SDXL / Flux / 中文提示词、SDXL 工作流、同一提示词多张图像、无元数据、损坏 PNG 与超大 JSON）：

```bash
node scripts/make-sample-workspace.mjs "C:/temp/pixtrace-sample" 36
# 追加 small / tiny 参数可生成大量小图，用于虚拟网格与索引压力测试
node scripts/make-sample-workspace.mjs "C:/temp/pixtrace-10k" 10000 tiny
```

仅前端调试：

```bash
npm run dev
```

## 检查与测试

```bash
npm run typecheck
cd src-tauri
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
# 5 万行检索延迟回归（默认忽略，release 模式运行）
cargo test --release --test search_test -- --ignored --nocapture
```

## 构建

安装版（NSIS + MSI）：

```bash
npm run tauri:build
```

MSI 由 Tauri 自动下载 WiX 3 工具链；网络受限时可只构建 NSIS：

```bash
npm run tauri:build -- --bundles nsis
```

如果直接使用 Cargo 构建可执行文件，必须启用 `custom-protocol` 特性，否则应用会尝试连接 Vite 开发服务器：

```bash
cd src-tauri
cargo build --release --features custom-protocol
```

便携版（先构建可执行文件，再组装 zip）：

```bash
npm run tauri:build -- --no-bundle
npm run package:portable
```

便携包会包含 `PixTrace.exe`、`portable.flag`、`启动 PixTrace.cmd`、`README.txt` 与用户指南。启动脚本会检测 WebView2，缺失时给出安装提示。若已有 WebView2 固定运行时目录，可生成自带运行时的完整版：

```bash
npm run package:portable -- --webview2 "C:\path\to\Microsoft.WebView2.FixedVersionRuntime.x.x.x.x-x64"
# 或设置 PIXTRACE_WEBVIEW2_DIR 环境变量
```

汇总安装包、便携包并生成 SHA-256：

```bash
npm run release:checksums
```

产物输出到 `dist-release/`，包含 `SHA256SUMS.txt`。

便携版目录中的 `portable.flag` 决定运行模式；存在时设置、日志与 WebView2 用户数据写入程序目录 `data/`，否则写入 `%APPDATA%\PixTrace`。可用 `--portable` / `--installed` 或环境变量 `PIXTRACE_PORTABLE=1` 强制覆盖。

### 代码签名

使用 Authenticode 证书签名发布产物：

```powershell
$env:PIXTRACE_SIGN_PFX = "C:\certs\pixtrace.pfx"
$env:PIXTRACE_SIGN_PASSWORD = "***"
.\scripts\sign-windows.ps1 .\dist-release\PixTrace_0.3.3_x64-setup.exe
```

也可以使用证书指纹：

```powershell
$env:PIXTRACE_SIGN_THUMBPRINT = "ABCDEF..."
.\scripts\sign-windows.ps1 .\dist-release\*.msi
```

签名后重新运行 `npm run release:checksums`，确保校验文件对应最终产物。

## 目录

- `src/`：Vue 3 前端
- `src-tauri/`：Tauri 2 / Rust 后端
- `docs/PROJECT_PLAN.md`：项目计划（功能、架构、里程碑）
- `docs/USER_GUIDE.md`：用户指南（打开目录、检索、缓存、分发与常见问题）
- `scripts/`：资源生成、便携版打包、校验与签名脚本

## 索引位置

打开工作目录后，PixTrace 在目录内创建 `.pixtrace/index.db`。删除该目录只会丢失索引与缩略图缓存，不影响原始图像；评分快照保存在 `.pixtrace/ratings.json`，增量日志在 `.pixtrace/ratings.journal`，重建索引后会自动恢复。
