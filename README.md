# LaiDeskLa 来桌面啦

Windows 桌面分区工具：**1 块真桌面 + 4 个文件夹分区 + 顶部状态栏**。
Rust 编写，单文件 exe，无安装程序，不写注册表（开机自启开关除外）。

![icon](rust/assets/app-icon.png)

## 它长什么样

- **区块 1（左上）是真桌面**：不放框、不覆盖、不动你的桌面图标，系统图标原生显示。
- **区块 2–5 是文件夹框**：分区就是真实文件夹，命名为「区块.子号.显示名」
  （如 `5.1.工作分区`、`5.2.游戏分区`），放在 `文档\桌面\` 下、不隐藏；
  框盖在桌面对应区域显示真实内容。每个区块可有多个子分区，右键状态栏按钮切换。
- **顶部状态栏**（AppBar 占顶 28 DIP）：分区显隐按钮、快捷方式复查、系统监控（网速/CPU/温度/内存/磁盘/GPU）、搜索、时钟、版本号。
- **框内无感**：无标题、底色与桌面一致、图标与桌面同尺寸、双行标签、无滚动条
  （文件超量不显示，去文件夹里整理），分割线可在托盘菜单开关。

## 文件操作都是真的

- 拖入框内 = 真实移动文件（按住 Ctrl 复制；重名自动加后缀，绝不覆盖）
- 跨框拖动 = 真实移动；拖出回桌面默认剪切
- 框内拖动换位，位置按子分区保存
- 右键是真 Shell 菜单；F2 改名；Delete 进回收站
- 商店应用（无文件目标的 PIDL 快捷方式）也能取到真图标

## 使用

1. 到 [Releases](https://github.com/dmxxling/LaiDeskLa/releases) 下载 `LaiDeskLa.exe`，放任意目录直接运行。
2. 首次运行会在 `文档\LaiDeskLa\` 自建四个编号分区文件夹；已有编号文件夹时自动识别绑定，不会动你的文件。
3. 配置在 `%AppData%\LaiDeskLa\config.json`（损坏时自动备份重建）；托盘或状态栏右键打开设置页（通用/分区/状态栏/搜索/备份/关于），改动即时生效。全局搜索热键默认 Ctrl+Alt+Space，支持拼音首字母。
4. 自检：`LaiDeskLa.exe --selftest`（在临时目录验证，不碰真实桌面）。

> exe 未做代码签名，首次运行 Windows SmartScreen 会弹警告，点「更多信息 → 仍要运行」即可。
> Release 里的 exe 由 GitHub Actions 从本仓库公开源码自动编译，构建过程可查。

## 从源码构建

需要 Rust stable（Windows 上直接构建，或 Linux 交叉构建到 `x86_64-pc-windows-gnu`，
后者还需 MinGW-w64 工具链）：

```bash
cargo test --workspace
cargo build -p laideskla --release
```

## 许可

[MIT](LICENSE)
