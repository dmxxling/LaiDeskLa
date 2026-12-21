# LaiDeskLa 来桌面啦 Rust 主程序（v2.9.0 稳定性与多屏候选）

Rust 实现与 C# v1.4.3 功能等价，v2.2.0 起为现行主力，v2.2.1–v2.2.5 逐项修复
（状态栏布局/字体/双行标签/框内拖动/商店图标/分割线开关），v2.3.0 全面改名
LaiDeskLa 来桌面啦（包名 `laideskla`、状态栏左标「来桌面啦」、配置目录
`%AppData%\LaiDeskLa\` 自动迁移旧配置、无绑定首跑自建编号分区）。
PC 已于 2026-12-17 18:36 部署 v2.3.0 真机验证（安装位置 `Programs\LaiDeskLa\LaiDeskLa.exe`、
快捷方式与自启已改名，状态栏左标「来桌面啦」）。原 **v2.4.0 已通过用户验收**，制品保持不变；v2.4.1–v2.8.0 候选均独立保留；当前 **v2.9.0** 为稳定性与多屏候选，自动化验证和 Release 构建通过。v2.4.1–v2.9.0 的真机统一验收由用户安排；v2.3.0 仍是已部署稳定版。
规格与坑见 [`docs/交接说明.md`](../docs/交接说明.md)，版本史见
[`docs/更新说明.md`](../docs/更新说明.md)。

## 构建与验证

本次锁定的发行目标是 **x86_64-pc-windows-gnu**。Windows PC 可直接运行单文件候选程序，不需安装 Rust 工具链；已验收制品 `artifacts/LaiDeskLa-Rust-v2.4.0.exe`、已交付 `artifacts/LaiDeskLa-Rust-v2.4.1.exe` 与 v2.4.2–v2.8.0 候选均保持原样，当前候选为 `artifacts/LaiDeskLa-Rust-v2.9.0.exe`。Linux 交叉构建还需要 Rust stable、Windows GNU Rust target 和 MinGW-w64 工具（包括 `x86_64-w64-mingw32-windres`、`ar`、`dlltool`）。

在仓库根目录复现构建与验证：

```bash
rustup target add x86_64-pc-windows-gnu
cargo fmt --all -- --check
cargo test --workspace
cargo run -p laideskla -- --selftest
cargo clippy -p laideskla --target x86_64-pc-windows-gnu --all-targets -- -D warnings
cargo check -p laideskla --target x86_64-pc-windows-gnu --all-targets
cargo build -p laideskla --release --target x86_64-pc-windows-gnu
```

v2.9.0 自动化验证通过：格式检查、workspace 单测 **94/94**（库 91 项、缓存 3 项）、`--selftest` **25/25**、Windows GNU 全目标 `cargo check`、严格 Clippy（`-D warnings`）与 Release 构建。新增默认关闭的托盘 watchdog，异常退出后最多重启五次并写带时间戳日志；重复启动向现有实例发唤醒消息。Explorer `TaskbarCreated`、锁屏/解锁、电源恢复、显示/DPI/设备变化会触发去抖恢复，重建分区框、tooltip、托盘和 AppBar；布局按主屏，状态栏全屏期间隐藏并在恢复时不激活地显示。桌面框层级仅在桌面/全屏状态边界重申，目录 watcher 采用可取消的 overlapped I/O 并在关闭时 join。候选 exe `artifacts/LaiDeskLa-Rust-v2.9.0.exe` 为 **1,442,304 字节**，SHA-256 `8bec5ad0cb28b73b3225276744b00e8c0dec52982ec1912d870368183c070e36`，PE FileVersion/ProductVersion 均为 `2.9.0.0`。Explorer 重启、睡眠/解锁、多屏/DPI/副屏热插拔、Win+D/任务视图/全屏游戏、崩溃恢复和 24 小时工作集/句柄比较尚待用户安排的 Muse 真机验收；验收通过前不推送公开 Release。

v2.8.0 自动化验证通过：格式检查、workspace 全目标单测 **93/93**（库 90 项、缓存 3 项）、`--selftest` **25/25**、Windows GNU 严格 Clippy（`-D warnings`）、全目标 `cargo check` 与 Release 构建。状态栏设置新增网速总开关与独立上/下行开关，旧配置方向项缺省时继承旧 `network` 总开关；网速仍按 1024 进制。增加不装驱动的 ACPI/WMI 热区温度查询：系统 PowerShell 每 30 秒查询一次、单次超时 3 秒，无有效值显示 `--`；固件热区不保证等同 CPU 核心/封装温度。温度详情与 GPU 同属中档，窄屏最低档继续保留网速、CPU 使用率和内存。图标句柄缓存容量 256 项、FIFO 淘汰；绘制中的图标由 `Arc` 保活。候选 exe `artifacts/LaiDeskLa-Rust-v2.8.0.exe` 为 **1,408,000 字节**，SHA-256 `151b2410796b74dd6e8c463a5b5d1bd4ae46d451839a131996c1b029dc2b259c`，PE FileVersion/ProductVersion 均为 `2.8.0.0`。CPU/内存占用实测、真实 WMI 读数、与任务管理器/TrafficMonitor 数值同屏对照及监控关闭后的线程退出，均待用户安排的 Muse 真机验收；未推送公开 Release。

v2.7.0 自动化验证通过：格式检查、workspace 单测 **85/85**、`--selftest` **25/25**、Windows GNU 严格 Clippy（`-D warnings`）、全目标 `cargo check` 与 Release 构建。分区框默认显示 `+N` 溢出徽章，可在设置中关闭；点击打开可滚动临时列表，关闭不修改原格位。新增空分区提示、四边图标留白、四档 DPI 几何检查，以及可关闭的淡入（6×15ms）；多文件拖放改为分配并保存互不冲突的格位。候选 exe `artifacts/LaiDeskLa-Rust-v2.7.0.exe` 为 **1,383,936 字节**，SHA-256 `af974c5c0e2eda9ea1004dad7bbc52fbebc66222f8a797e0f102cf4603cd2254`，PE 资源含版本字符串 `2.7.0.0`。此候选尚未 Muse 真机验收；用户安排 v2.9.0 后统一验收。

v2.6.0 自动化验证通过：格式检查、workspace 单测 **80/80**、`--selftest` **25/25**、Windows GNU 严格 Clippy（`-D warnings`）、全目标 `cargo check` 与 Release 构建。默认全局热键为 `Ctrl+Alt+Space`，支持设置中修改或关闭；热键冲突有明确提示。搜索聚焦于分区目录、真实桌面和开始菜单快捷方式，目录遍历有规模限制、不做全盘索引；支持拼音首字母，来源和路径尾段可区分同名结果。候选 exe `artifacts/LaiDeskLa-Rust-v2.6.0.exe` 为 **1,358,848 字节**，SHA-256 `27e85e018f6a179fa505c1a5ed9916ec6276d88141eef788592dc9ab92eb4ad6`，PE FileVersion/ProductVersion 均为 2.6.0.0。此候选尚未 Muse 真机验收；用户安排 v2.9.0 后统一验收。

v2.5.0 自动化验证通过：格式检查、workspace 单测 **77/77**、`--selftest` **25/25**、Windows GNU 严格 Clippy（`-D warnings`）、全目标 `cargo check` 与 Release 构建。设置窗由托盘与状态栏右键进入，分通用、分区、状态栏、搜索、备份、关于六页；候选 exe **1,293,312 字节**，SHA-256 `063161637120e5501b1774be1cefb927e1bcfbbb202ed2846f677388af0d590b`，PE FileVersion/ProductVersion 均为 2.5.0.0。Muse 真机验收由用户安排在 v2.9.0 完成后进行。

v2.4.2 自动化验证通过：格式检查、workspace 单测 **73/73**、`--selftest` **25/25**、Windows GNU Clippy（`-D warnings`）、全目标 `cargo check` 与 Release 构建。新增回归覆盖五份备份轮转、旧版字段重载保存、坏配置原因保留/拒绝覆盖、删除配置后保留已有分区及 1 MiB 单份日志轮转。候选 exe **1,028,096 字节**，SHA-256 `30ddb6ac9362613d03d50e13b163672f0943d27727bc9f225d578a1dd2e4afe1`，PE FileVersion/ProductVersion 均为 2.4.2.0。它不是 Muse 真机验收结果；已交付的 v2.4.1 exe 仍为 **1,019,392 字节**、SHA-256 `a999e5f6cc984c91b44607b9c3b3a42eb777346cf430d22e17dbe640f47c7951`。

v2.4.1 候选自动化验证通过：workspace 单测 **70/70**、`--selftest` **25/25**；回归覆盖 BOM 加载并保留未知字段、修改后无 BOM 保存/重载，以及损坏配置拒绝覆盖并保留原文件。该候选制品未被 v2.4.2 替换。

## v2.4.1 BOM 兼容复测（历史候选，隔离目录）

此流程只在 `%TEMP%` 下建立测试配置和分区目录，不接触 `%AppData%\LaiDeskLa\config.json` 或真实分区。先退出已运行的 LaiDeskLa，再在 PowerShell 仓库根目录执行：

```powershell
$TestRoot = Join-Path $env:TEMP ("LaiDeskLa-v241-test-" + [guid]::NewGuid())
$ConfigDir = Join-Path $TestRoot "config"
$PartitionRoot = Join-Path $TestRoot "partitions"
New-Item -ItemType Directory -Force $ConfigDir | Out-Null
$Body = [System.Text.Encoding]::UTF8.GetBytes('{"showTopBar":true,"showMonitor":false}')
$Bom = [byte[]](0xEF,0xBB,0xBF)
$Fixture = [byte[]]($Bom + $Body)
[System.IO.File]::WriteAllBytes((Join-Path $ConfigDir "config.json"), $Fixture)
$env:LAIDESKLA_CONFIG_DIR = $ConfigDir
$env:LAIDESKLA_ROOT = $PartitionRoot
& .\artifacts\LaiDeskLa-Rust-v2.4.1.exe
```

首次启动时监控行应为关闭状态；在托盘菜单打开「系统监控」，退出程序，再用同一 PowerShell 会话运行一次 exe，确认监控行仍开启。退出后执行下列检查，结果应为 `False`（没有 BOM）和 `True`（设置已保存）：

```powershell
$ConfigFile = Join-Path $ConfigDir "config.json"
$Bytes = [System.IO.File]::ReadAllBytes($ConfigFile)
$Bytes[0] -eq 0xEF -and $Bytes[1] -eq 0xBB -and $Bytes[2] -eq 0xBF
(Get-Content $ConfigFile -Raw | ConvertFrom-Json).showMonitor
```

## 已实现范围

- 28 DIP 顶栏注册 AppBar；四个分区文件夹框嵌入 Explorer `SHELLDLL_DefView`，按主屏物理坐标布局，并处理 Explorer 宿主重建。
- 状态栏支持四区显隐、淡高亮、子分区切换与锁定、搜索、时钟、版本显示、快捷方式重复项复查；`showTopBar` 可持久化。
- 文件框支持实时目录监视与防抖、异步 Shell 图标缓存、商店快捷方式 PIDL 取图与透明空图回退、图标格顶边距 8 DIP、单击选中/双击或回车打开、Esc、Ctrl/Shift 多选、方向键与 Home/End/PageUp/PageDown 导航、F2、Delete、真实 Shell 右键菜单与空白处菜单；v2.7.0 加入空框提示、默认启用的溢出徽章/临时查看浮层和淡入选项。
- 文件操作支持 Ctrl+A/C/X/V、拖入移动、Ctrl 复制、跨框移动、重名加序号不覆盖、拖出默认剪切；框内换位按各自子分区保存，支持多项拖动与多选 Shell 菜单。v2.7.0 为多文件拖入逐项分配唯一持久化格位，并为 Shell 菜单增加“删除到回收站”。
- 托盘、单实例、自启开关、程序与托盘图标、版本资源、自检及图标/Shell 菜单探针入口已接入。
- v2.5.0 增加托盘与状态栏标识右键入口的原生 Win32 六页设置窗口：通用、分区、状态栏、搜索、备份、关于；改动即时生效并持久化，支持分区管理、搜索范围、状态栏显示项、config 导入/导出/备份恢复、自检和诊断复制。导入与恢复校验 JSON 结构及分区路径；未知字段保留。热键冲突检查和拼音选项已可配置。
- v2.6.0 将可配置的全局热键接入原生搜索浮窗，默认 `Ctrl+Alt+Space`；方向键、回车、Esc 与焦点恢复可用。搜索按配置范围递归查找分区、真实桌面及开始菜单快捷方式，限流并跳过符号链接；拼音首字母匹配与前缀/包含/首字母排序；结果显示来源和路径尾段。
- 配置按完整 JSON 保留已知和未知字段，优先读取 `subPositions` 并兼容旧 `itemPositions`；v2.4.1 读取时剥除 UTF-8 BOM、保存无 BOM JSON；v2.4.2 在覆盖前保留 `config.json.bak1`–`config.json.bak5`，加载失败会记下路径与错误原因、保留原文件并弹出托盘气泡。测试配置可用 `LAIDESKLA_CONFIG_DIR` 隔离。默认真实配置路径仍为 `%AppData%\LaiDeskLa\config.json`。
- 顶栏中间列右对齐一行系统监控（方案 A，见下节）；采集在独立线程，顶栏只读快照。

## 系统监控（顶栏方案 A）

`src/monitor/` 由 `monitor-prototype` v0.2 并入，采集路径与口径不变：

- **网速**：`GetIfTable2`，要求 `HardwareInterface && !FilterInterface`（剔掉 WFP/QoS/VirtualBox 等 NDIS
  过滤驱动接口）+ 虚拟网卡名字过滤 + 逐网卡求差再相加；严格口径全空时退回旧口径并在快照里标
  `net.fallback`。这是 v0.2 修掉「网速 ×7」的那套逻辑。
- **CPU / 内存 / 盘符**：`GetSystemTimes`、`GlobalMemoryStatusEx`、`GetLogicalDriveStringsW` +
  `GetDiskFreeSpaceExW`（fixed 全收，removable/ramdisk 有介质才收，网络盘与光驱不收）。
- **磁盘读写与活动时间 / GPU 占用**：PDH（一律 `PdhAddEnglishCounterW`），GPU 3D 按引擎折叠后取最忙引擎。
- **GPU 温度**：运行时 `LoadLibraryExW(LOAD_LIBRARY_SEARCH_SYSTEM32)` 加载 `nvml.dll`（只认函数名与公开
  结构，不链接 NVIDIA SDK），无 N 卡时静默跳过。
- **硬盘温度**：`\\.\PhysicalDriveN` + `IOCTL_STORAGE_QUERY_PROPERTY(StorageDeviceTemperatureProperty)`，
  每 30 秒刷新，盘符经 `IOCTL_STORAGE_GET_DEVICE_NUMBER` 关联；**需要管理员权限**，否则整项跳过（其余指标
  照常）。
- **CPU 区域温度**（v2.8.0）：系统 PowerShell 查询 WMI `root\WMI:MSAcpi_ThermalZoneTemperature`，取返回热区中
  最高的有效值；每 30 秒刷新、单次 3 秒超时，不安装 ring0 驱动。没有可用值时显示 `--`。热区映射由固件定义，
  不保证代表 CPU 核心/封装温度；须在 Windows 真机确认本机 WMI 是否提供读数。

线程模型：`monitor::spawn()` 起一个后台线程（默认 1000 ms，钳在 250–10000 ms），线程内 prime 基线后循环
采集，写入全局最新快照并用 `PostMessageW(WM_APP+33)` 通知顶栏重绘；UI 线程从不调用 PDH/WMI/IOCTL。窗口销毁或
托盘关掉监控时 `MonitorThread::stop()` 置停止标志（condvar 立即唤醒）并 join，PDH 查询与 `nvmlShutdown`
随之释放；WMI 查询在线程内独立运行，退出时停止并 join，若正处于查询阶段可能最多等待其 3 秒超时。

显示（严守 28 DIP，不加高、不加行）：左锚定，右端停在版本号左侧 8 DIP，左端从分区按钮 4 右侧 8 DIP 起
（v2.9.3 起顶栏不再有独立「快捷方式复查」按钮），12–14 DIP 字号随主题取色（深/浅两套 `theme::Palette`），
CPU/MEM/盘占用 ≥90%、GPU ≥95% 转主色。上下传箭头用 GDI 自绘粗箭头（固定宽槽）。按 GDI 实测宽度自动降级：

| 档 | 显示内容 |
|---|---|
| 宽 | `↑1.18M ↓8.02M  CPU 12%  CPU温度 54C  MEM 58%  C:63% 45C  GPU 23% 56C` |
| 中（放不下盘符） | 去掉 `C:63% 45C`，保留 CPU 温度和 GPU |
| 窄（再放不下 GPU） | 只留网速 + CPU + 内存 |
| 过窄 | 整行隐藏 |

配置项（旧 `config.json` 无键时按默认，不需要迁移）：`showMonitor`（bool，默认 `true`，
读时也接受 `show_monitor`）、`monitorIntervalMs`（u64，默认 `1000`，钳 250–10000，读时也接受
`monitor_interval_ms`）。托盘右键菜单「系统监控」勾选项可即时开关并持久化。设置页的 `monitorItems.network`
是网速总开关；新增 `networkUpload`、`networkDownload` 独立开关，旧配置缺少方向键时继承总开关。`temperature`
关闭时隐藏 CPU、GPU 和磁盘温度（包括不可用温度占位）；窄屏按原次序先去磁盘，再降到基础网速/CPU/内存行。

## 验收状态

v2.2.0 经 Muse 真机统一验收（修复挂死后启动/顶栏/四框/切换通过）换为主力，
v2.2.1–v2.2.5 逐项真机验证部署；v2.3.0 已于 2026-12-17 18:36 部署并真机验证；详见 `docs/验收说明-v2.2.0-Rust一步到位.md`
与更新说明各条。挂账：拖放/右键/搜索输入逐项点验未全做，日常使用发现问题再修。
**v2.4.1 候选**待真实配置持久化复测；**v2.4.2–v2.9.0 候选**自动化验证通过，但未做 Muse 真机验收。v2.8.0 的 WMI 温度读数、CPU/内存占用、同屏数值对照以及关闭监控后采样线程退出尚待真机实测；v2.9.0 的 Explorer 恢复、多屏/DPI、全屏/桌面切换、watchdog 与 24 小时工作集/句柄对比也待真机验证。CPU <0.5%、工作集 <50MB 是目标，不是已测结果。用户将安排 Muse 对整批改进统一真机验收；验收通过前不推送公开 Release；已验收 v2.4.0 与已交付 v2.4.1 制品保持不变。

## 构建坑记录

`winres` 生成的 GNU 静态资源库含 `.rsrc` 对象，但 GNU 链接器可能因对象没有被引用的符号而将其丢弃。构建脚本现把 `resource.o` 直接传给二进制链接步骤；release EXE 经 PE 检查确认资源节和版本字符串实际存在。
