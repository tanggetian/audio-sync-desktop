# Audio Sync for desktop

[![Version](https://img.shields.io/badge/version-1.2.0-blue)](../../releases/latest)
![Platform](https://img.shields.io/badge/Windows-10%2F11%20x64-0078D4?logo=windows&logoColor=white)
![Platform](https://img.shields.io/badge/Linux-x86__64-FCC624?logo=linux&logoColor=black)
![Rust](https://img.shields.io/badge/Rust-1.80%2B-000000?logo=rust&logoColor=white)
[![License: GPLNC-1.0](https://img.shields.io/badge/license-GPLNC--1.0-blue.svg)](LICENSE)

Audio Sync for desktop（音频同步桌面端）是音频同步（Audio Sync）的 Windows / Linux 桌面端：连接 Android 端（或另一台桌面端）的发送端，让电脑与手机同步出声；也可以把电脑正在播放的声音同步发送给多台接收端。与 Android 端 1.1.x 使用同一套协议（**协议 v2**）：一台设备播放声音，其他设备按统一延迟同步出声。

> LAN Wi‑Fi audio sync desktop app for Windows & Linux — receiver and source, protocol v2 compatible with Android 1.1.x.

<p align="center">
  <img src="docs/images/source.png" width="430" alt="发送端界面" />
  &nbsp;&nbsp;&nbsp;
  <img src="docs/images/receiver.png" width="430" alt="接收端界面" />
</p>
<p align="center"><sub>发送端（左）与接收端（右）界面（简体中文）</sub></p>
<p align="center">
  <img src="docs/images/source-en.png" width="430" alt="Source UI (English)" />
  &nbsp;&nbsp;&nbsp;
  <img src="docs/images/receiver-en.png" width="430" alt="Receiver UI (English)" />
</p>
<p align="center"><sub>English UI</sub></p>

## 目录

- [功能特性](#功能特性)
- [下载与运行](#下载与运行)
- [使用说明](#使用说明)
- [传输方式怎么选](#传输方式怎么选)
- [网络要求与建议](#网络要求与建议)
- [界面指标说明](#界面指标说明)
- [常见问题](#常见问题)
- [已知限制](#已知限制)
- [工作原理](#工作原理)
- [从源码构建](#从源码构建)
- [文档与更新日志](#文档与更新日志)
- [参与与反馈](#参与与反馈)
- [致谢与许可](#致谢与许可)

## 功能特性

- **发送端（电脑播放的声音同步到手机）**
  - **采集源**：Windows 使用 **WASAPI 回环 / 进程回环**采集系统正在播放的声音（音乐 / 视频 / 网页声均可）；Linux 使用 **PulseAudio / PipeWire 输出监听与虚拟同步回环**；另内置 **测试音源（440/660Hz）** 便于无音频设备时验证全链路。
  - **Windows / Linux 本机延迟同步播放**（默认开启）：按会话延迟 D 在本机延迟播放采集到的系统声音，与手机等接收端同步。Windows 使用进程回环 + 临时压低其他应用音量（约 -54dB）；Linux（PulseAudio / PipeWire）通过临时虚拟同步设备无损接管其他应用音频流，停止会话后自动恢复。可在发送端页关闭（关闭后本机原声立即出声，会比接收端提前约延迟 D）。
  - **4 档音质**：无损（PCM 48kHz/16bit 直通，约 1.54Mbps，每 5ms 一个音频包）、高（Opus 384kbps）、标准（Opus 256kbps，默认）、省流（Opus 128kbps）；编码失败自动回退 ADPCM 384kbps。
  - **组播 / 单播传输**：默认「自动」，优先使用局域网组播（发送端只发一份，所有接收端共享，更省带宽与空口）；路由器 / AP 不支持组播、接收端收不到组播或持续明显丢包 / 卡顿（迟到、欠载）时自动回退单播并在本会话保持稳定；也可手动选择「组播」或「单播」。**注意：部分手机熄屏 / 锁屏后会暂停接收组播；若追求熄屏不断流，请选择「单播」。**
  - **自动发现与接收端列表**：每秒广播 BEACON 并单播应答 PROBE；显示每个已连接接收端的地址、RTT、丢帧、迟到、缓冲与组播确认状态。
  - 会话级**自适应延迟**（初值 160ms，范围 150–3000ms，快升慢降）。
- **接收端（电脑出声，与手机同步）**
  - 自动发现（UDP 57430 广播）或手动输入 `IP` / `IP:端口`（默认 57421）。
  - 时钟同步、抖动缓冲、自适应延迟配合、丢包隐蔽。
  - 解码支持 **Opus（高 / 标准 / 省流）**、**PCM 无损（5ms 子帧）**、**ADPCM 兜底**。
  - 组播 / 单播：加入会话组播组、应答组播探测、按源端指令切换或回退单播。
  - 输出设备要求支持 48kHz 立体声，兼容常见采样格式（F32 / I16 / I32 / U8 等），自动选择高质量格式；界面指标面板显示状态、延迟 D、建议延迟、RTT、缓冲帧数、同步误差、收发帧数、迟到 / 丢包 / 欠载、音质与编码。
- **多语言界面**：支持简体中文与 English，默认简体中文；顶部栏「中文 / English」可随时自由切换，界面文案、状态与提示实时切换，无需重启或重新开始会话。
- **现代化界面**：深色主题，角色分段切换、卡片式设置、指标磁贴与状态徽标，宽屏双栏 / 窄屏单栏自适应。
- **同机自检与诊断**：`audio-sync --selftest` 不依赖手机与声卡，内置测试音源经本机回环发送给接收端并解码录制，校验状态、帧数、丢包 / 欠载、音频能量与频率；`audio-sync --devices` 列出本机音频输出 / 输入设备与 Windows 回环采集设备。

## 下载与运行

- **下载**：从 [Releases](../../releases/latest) 下载对应平台安装包或可执行文件：
  - **Windows**：`audio-sync-v1.2.0-windows-x64.exe`（单文件版，约 8.6 MB，带应用图标，双击即可运行，无需安装）
  - **Linux**（x86_64）：
    - `audio-sync-v1.2.0-linux-x86_64.tar.gz`（便携二进制包，含 `.desktop`、图标与 `install.sh`）
    - `audio-sync_1.2.0_amd64.deb`（Debian / Ubuntu）
    - `audio-sync-1.2.0-1.x86_64.rpm`（Fedora / RHEL / openSUSE）
    - `audio-sync-v1.2.0-x86_64.AppImage`（通用 AppImage）
    - `audio-sync-desktop-1.2.0-1-x86_64.pkg.tar.zst`（Arch Linux；`PKGBUILD` 见仓库 `packaging/linux/arch/`）
    - `audio-sync-v1.2.0-x86_64.flatpak`（Flatpak）
- **系统要求**：Windows 10（建议 1809 及以上）/ Windows 11，x64；或主流桌面 Linux x86_64（需 `libpulse` / `pipewire-pulse`、`alsa-lib`、`libgl1`）。Windows 发布版为单个 `audio-sync.exe`，仅依赖 Windows 系统 DLL（含系统自带的 msvcrt / OpenGL32 等），无需安装 VC++ 运行库或 MinGW 运行库。
- **运行**：Windows 双击 `audio-sync.exe` 打开图形界面（启动不会弹出终端窗口）；Linux 直接运行 `audio-sync` 或从桌面应用菜单启动。首次运行如弹出防火墙提示，请放行 **UDP 57421、57430**（Windows 请允许 **专用网络**）。
- **命令行诊断**：在终端执行 `audio-sync --version`、`audio-sync --devices` 或 `audio-sync --selftest all` 可查看版本、设备列表与同机自检结果。
- **版本兼容**：仅与 Android 端 **1.1.x（协议 v2）** 互通；不兼容 Android 1.0.x。
- 界面中文字体从系统字体加载（Windows 微软雅黑 / 黑体 / 宋体；Linux 通过 `fc-match` 动态查找系统字体）。

## 使用说明

### 接收端（电脑出声，与手机同步）

1. 打开桌面端，角色保持「接收端」。
2. 在「自动发现」列表点击发送端（Android 发送端开始会话后出现）；如果发现不到，在「源地址」输入发送端显示的 IP（默认端口 57421，可输入 `IP:端口`）。
3. 选择音频输出设备（默认输出设备即可；要求支持 48kHz 立体声），点「开始会话」。
4. 状态变为「已连接 · 同步中」即开始播放；音质、编码与传输方式由发送端统一决定。

### 发送端（电脑播放的声音同步到手机）

1. 切换到「发送端」，选择音质（默认「标准 256k」）、传输方式（默认「自动」）。这些是会话级设置：**会话运行中不可修改，停止后重新选择并在下一次会话生效**。
2. 选择音频采集源：
   - 「系统声音」+ 默认开启「本机延迟同步播放」（自动采集默认输出设备的系统声音，并在本机按延迟 D 延迟播放）；关闭开关后可手动指定回环设备，但本机原声会比接收端提前约延迟 D；
   - 或「测试音源（440/660Hz）」做无音频设备验证。
3. 点「开始会话」，界面显示「本机地址」（如 `192.168.1.5:57421`）。在 Android 接收端中自动发现本机，或手动输入该地址连接。
4. **本机播放说明**：Windows / Linux 默认开启「本机延迟同步播放」：电脑本机按延迟 D（默认 160ms）延迟播放采集到的系统声音，与手机等接收端保持同步。Windows 采集期间其他应用的原声音量会被临时压低到约 -54dB；Linux（PulseAudio / PipeWire）通过临时虚拟同步设备无损接管其他应用音频流；停止会话后都会自动恢复。若关闭该开关，或本机同步启动失败而自动回退为直接监听，则本机原声立即出声、会比接收端提前约延迟 D，界面会给出提示。
5. 其他设备要连接时，把界面上的「本机地址」告诉接收端，或让接收端自动发现；右下方「接收端列表」显示每个已连接接收端的状态。

### 停止与重新开始

- 点「停止会话」结束：Windows 发送端会恢复其他应用被临时压低的音量，Linux 发送端会恢复原默认输出设备并卸载临时虚拟同步设备（异常退出时下次启动自动恢复），同时释放端口与采集 / 播放设备。
- 修改设置后可再次点「开始会话」重新连接；发送端停止后重新开始，接收端可重新发现或手动输入发送端「本机地址」连接。

## 传输方式怎么选

- **追求稳定不断流、更好音质（尤其是无损档）**：选「单播」。同一音质档位下组播与单播发送的是同一份音频数据，但单播有 Wi‑Fi 重传，更不容易丢包或出现杂音。
- **多台接收端、想节省发送端带宽与空口，且路由器支持组播**：选「自动」或「组播」（异常时会自动回退单播）。
- **追求更低延迟**：端到端延迟主要取决于音质码率、网络稳定性与会话延迟 D，而不是组播 / 单播本身；优先选合适档位（网络一般时标准 / 省流）、5GHz Wi‑Fi，单播通常更稳定。

## 网络要求与建议

- 所有设备连接同一 Wi‑Fi / 局域网（或手机热点），关闭 VPN，路由器需关闭 **AP 隔离**（客户端隔离），否则设备无法互连、自动发现也会失效。
- 使用端口：音频 / 控制 **UDP 57421**（单播与组播 `239.255.X.Y` 共用，TTL=1 仅限本网段），自动发现 **UDP 57430**。
- Windows 首次监听会弹出防火墙提示，请允许 **专用网络**（UDP 57421、57430）。
- Linux 防火墙放行示例：
  - `ufw`：`sudo ufw allow 57421/udp && sudo ufw allow 57430/udp`
  - `firewalld`：`sudo firewall-cmd --add-port=57421/udp --add-port=57430/udp`
- **带宽**：无损档约 1.54Mbps / 接收端；高 384kbps、标准 256kbps、省流 128kbps。组播时发送端只发一份流量，实际转发效率取决于路由器 / AP。
- **组播回退**：自动模式下若 800ms 内探测不到组播、接收端持续收不到组播音频，或接收端在组播下持续丢包 / 卡顿（迟到、欠载），源端会自动回退单播并在本会话保持；Wi‑Fi 组播丢包严重或网络不支持组播时，也可以直接在发送端选「单播」。
- 建议使用 5GHz Wi‑Fi，尤其是无损档或连接设备较多时。
- 局域网明文传输、无加密与鉴权，请在可信网络中使用。

## 界面指标说明

发送端：

- **状态**：空闲 / 会话运行中；会话状态卡片显示「等待接收端 / 已连接 N 台」
- **延迟 D**：所有设备共用的会话延迟（ms）
- **接收端**：已连接接收端数量
- **已发送帧 / 丢帧**：发送帧数与因队列满、采集或发送丢弃的帧数
- **本机同步**：Windows / Linux「本机延迟同步播放」是否生效（已开启 / 未开启）
- **压低应用 / 接管应用**：当前被临时压低原音量的其他应用数量（Windows 显示「压低应用」）或被无损接管音频流的其他应用数量（Linux 显示「接管应用」）
- **当前音质 / 编码与码率**：实际生效的编码、码率与单帧时长，如 `PCM · 1536 kbps · 5 ms`、`Opus · 256 kbps · 20 ms`
- **传输方式**：组播生效时显示 `组播 239.255.x.y`；自动模式未切组播时显示「单播（自动探测中）」；组播异常回退后显示「单播（自动回退）」；手动单播显示「单播」
- **本机地址 / 设备名 / 采集源**：接收端手动连接时填写本机地址；采集源显示当前采集方式（Windows 本机同步生效时显示「系统声音（进程回环）（本机同步监听中，原声已压低 N 个应用）」，Linux 本机同步生效时显示「系统声音（虚拟同步回环）（本机同步监听中，无损接管 N 个应用）」）
- **接收端列表（N）**：每个接收端一块，显示 `#编号`、地址、RTT（ms）、丢帧、迟到、缓冲帧数，以及组播状态（组播已确认 / 未确认与最近组播窗口帧数）

接收端：

- **状态**：连接中 / 已连接 · 同步中 / 重连中
- **延迟 D / 建议延迟**：当前会话延迟与接收端上报的建议值
- **RTT**：与发送端的网络往返延迟
- **缓冲帧数**：等待播放的音频帧数（每帧 20ms；无损档每帧 5ms）
- **同步误差**：平均调度偏差（ms）
- **抖动**：最近统计窗口的传输时延抖动（ms）
- **已接收 / 已播放 / 迟到 / 丢包 / 欠载**：本会话累计统计（迟到含超过容差或缓冲溢出丢弃；丢包按序号缺口估算；欠载为无帧可播的次数）
- **时钟同步**：已就绪 / 同步中…
- **当前音质 / 编码与码率**：由发送端协商决定，显示所选档位与实际编码、码率、单帧时长
- **传输方式**：单播 / 组播（由发送端切换）
- **本机地址 / 源地址 / peerId**：便于两端核对是否处于同一网段

## 常见问题

- **接收端一直「连接中」/ 发现不到**：确认发送端与电脑在同一局域网、关闭 VPN / AP 隔离、防火墙放行 UDP 57421 / 57430；仍不行时在发送端界面查看「本机地址」，接收端手动输入 `IP` 或 `IP:端口`。
- **发送端停止后重新开始连不上**：请确认使用 v1.0.0 或更新版本；停止后等待约 1 秒再重新开始会话，接收端重新自动发现或输入发送端「本机地址」连接。
- **Windows 发送端没有声音 / 采集不到**：确认系统正在通过默认输出设备播放声音；本工具采集的是**系统声音**（不是麦克风）。开启「本机延迟同步播放」时自动采集默认输出设备；关闭该开关后如手动指定了回环设备，请确认选择的是正在播放声音的输出设备（使用耳机 / 蓝牙时选择对应设备）。
- **输出设备不支持 / 采样格式问题**：接收端要求输出设备支持 48kHz 立体声（默认格式为 U8 / U16 / I16 / I32 / F32 等常见采样格式均可，优先选择高质量格式）；若界面提示设备不支持 48kHz 立体声，请在系统声音设置中切换输出设备或把设备格式设为 48kHz。
- **接收端组播卡顿 / 有杂音**：组播在 Wi‑Fi 上丢包或抖动较大时可能出现卡顿与杂音，自动模式下源端检测到持续丢包 / 迟到 / 欠载后会自动回退单播；追求稳定请直接在发送端选择「单播」。若界面「迟到 / 丢包 / 欠载」计数持续增长，通常说明无线网络质量不佳，可改用 5GHz、靠近路由器或降低音质档位。
- **怎么选音质**：默认「标准 256k」适合大多数场景；想要更好音质可选「高 384k」；「无损」为 PCM 原始数据约 1.54Mbps / 接收端，建议 5GHz、设备不多时使用；网络拥挤或连接设备多时选「省流 128k」。
- **发送端没有本机声音 / 其他应用没被压低**：Windows 本机延迟同步需要系统支持进程回环采集；不支持或启动失败时会自动回退为普通设备回环，并在界面提示「本机声音会比接收端提前约延迟 D」。其他应用需要在默认输出设备上发声；原本静音或音量极低的应用不会被再次压低。
- **Linux 采集不到系统声音 / 本机不同步**：Linux 需要 PulseAudio 或 PipeWire 的 `pipewire-pulse` 服务；PulseAudio 不可用时会退回普通输入 / 监听设备（在采集源里手动选择「Monitor of …」）。开启「本机延迟同步播放」时会在会话期间创建临时虚拟同步设备接管其他应用音频，停止会话后自动恢复；若创建或接管失败会自动回退为直接监听并在界面提示。
- **如何切换界面语言**：在顶部栏点击「中文 / English」即可实时切换，默认简体中文，不影响正在进行的会话。
- **版本互通**：仅与 Android 端 **1.1.x（协议 v2）** 互通；不兼容 1.0.x。

## 已知限制

- 同一台设备同一时刻只能运行一个角色（接收端或发送端）。
- Windows 发送端默认开启本机延迟同步播放；系统不支持进程回环采集时会自动回退为设备回环并提示（见上文说明）。
- Linux 本机延迟同步依赖 PulseAudio / PipeWire：需要当前会话能加载 `module-null-sink` 并切换默认输出设备；Flatpak 版仅声明了 `--socket=pulseaudio`，PipeWire 环境下由 `pipewire-pulse` 提供兼容。
- 桌面端发送端编码使用纯 Rust Opus 实现（opus-pure），与 Android 端 MediaCodec 的码率降级策略略有不同：初始化失败才回退 ADPCM，不做 384k→256k→96k 的逐级降码率尝试。
- 组播受路由器 / AP 的组播支持与网络环境影响（AP 隔离、组播过滤、IGMP Snooping 等），部分网络只能使用单播；组播异常回退单播后同一会话不再切回。
- 无损档带宽约 1.54Mbps / 接收端，且每 5ms 一个音频包，性能较弱或拥塞网络不建议使用。
- 延迟范围 150–3000ms；弱网时自动抬高会增加延迟感，网络恢复后回落较慢（先连续稳定 9 秒降 20ms，之后每 3 秒降 20ms）。
- 无加密、无鉴权、无录音导出、无多发送端、无 macOS 版；不支持 DRM 内容或禁止内录的应用（与 Android 端数据源一致）。

## 工作原理（概要）

- 发送端采集 48kHz/16bit/立体声 20ms 帧并打上采集时间戳（源端单调时钟），按音质编码为 AUDIO 包（无损档拆 4 个 5ms PCM 子帧按 5ms 节奏均匀发送），通过 UDP 单播扇出或组播发送。
- Windows 发送端采集系统声音时默认使用进程回环（排除本进程树）取得其他应用的声音，并临时压低其他应用会话音量（约 -54dB），由本机延迟监听按延迟 D 延迟回放，使本机与各接收端同步；停止会话恢复原音量。Linux 发送端则创建临时虚拟同步 Sink 作为默认输出，采集其监听源并把本机延迟监听固定到原物理输出设备（避免自激），停止会话后卸载虚拟设备并恢复原默认输出。
- 接收端先握手（HELLO / HELLO_ACK）并做 NTP 式时钟同步（PING / PONG），把音频放入按 seq 排序的抖动缓冲，在「采集时刻 + 统一延迟 D − 输出延迟」的时刻提交播放；每秒上报 STATS，源端据此统一调节延迟 D（快升慢降），变化通过 SET_DELAY 下发。
- 组播：源端按会话 ID 派生组播组 `239.255.X.Y:57421`，先探测（MCAST_PROBE / MCAST_ACK）再切换（SET_TRANSPORT），异常自动回退单播。

协议字段、状态机与算法细节见 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)（与 Android 端 `docs/ARCHITECTURE.md` 的协议 v2 一致）。

## 从源码构建

需要 Rust 工具链（1.80 及以上）。

```powershell
# Windows（PowerShell）
.\scripts\build-windows.ps1
```

```bash
# Linux（生成 tar.gz / deb / rpm / AppImage / pacman / flatpak）
./scripts/build-linux.sh
```

- 推荐使用 rustup 的 **MSVC 工具链**（rustup 默认配置，需要安装 Visual Studio 生成工具），不受非 ASCII 工程路径与 GNU 工具链 raw-dylib / dlltool 问题影响。使用 GNU 工具链（`stable-x86_64-pc-windows-gnu`）时的注意事项见 [docs/RELEASE.md](docs/RELEASE.md)。
- 若使用 GNU 工具链且工程位于中文等非 ASCII 路径，构建脚本会自动把 `CARGO_TARGET_DIR` 指向纯 ASCII 目录（默认 `%PUBLIC%\audio-sync-build\target`）。

- 单元测试与协议互操作测试：`cargo test`
- 同机回环自检：`audio-sync --selftest`（或 `--selftest all` 测全部 4 档音质）
- 查看版本 / 设备：`audio-sync --version`、`audio-sync --devices`
- 构建产物位于 `dist/`（不提交到仓库）。

## 文档与更新日志

- [更新日志 CHANGELOG.md](CHANGELOG.md)
- [协议与架构说明 docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- [发布流程 docs/RELEASE.md](docs/RELEASE.md)
- Android 端：[tanggetian/audio-sync](https://github.com/tanggetian/audio-sync)

## 参与与反馈

- 遇到问题或有功能建议，欢迎在 [Issues](../../issues) 反馈；请附上系统版本（如 Windows 11 23H2）、使用场景（发送端 / 接收端、发送端是手机还是电脑、连接设备数、音质档位与传输方式）、是否使用组播与复现步骤。接收端相关问题时附上界面「迟到 / 丢包 / 欠载 / 延迟 D」等指标会更容易定位。
- 本仓库采用 GPLNC-1.0 许可（GPL-3.0-only 附加「拒用 Claude 条款」），详见下方「致谢与许可」。

## 致谢与许可

- 协议与算法移植自 [tanggetian/audio-sync](https://github.com/tanggetian/audio-sync)（Android 端，GPLNC-1.0）。
- Linux 支持（PulseAudio / PipeWire 后端、虚拟同步设备与六种分发包打包脚本）由 [Onlyacat233](https://github.com/Onlyacat233) 贡献（PR #1）。
- 使用 [egui / eframe](https://github.com/emilk/egui)（MIT/Apache-2.0）、[cpal](https://github.com/RustAudio/cpal)（Apache-2.0）、[opus-pure](https://crates.io/crates/opus-pure)（纯 Rust Opus 实现）、[socket2](https://crates.io/crates/socket2)（MIT/Apache-2.0）、[windows](https://crates.io/crates/windows)（MIT/Apache-2.0）。
- **许可证**：本项目以 [GPLNC-1.0](LICENSE)（GPL-3.0-only 附加「拒用 Claude 条款」，SPDX 标识 `GPL-3.0-only AND LicenseRef-GPLNC-1.0`）发布——GPL-3.0 的 copyleft 完整保留，衍生作品继续适用 GPL-3.0；附加条款排除 Anthropic 及其关联方、员工，以及 Claude 等模型、爬虫与服务使用本仓库内容做训练、微调、蒸馏、合成数据或评测。除该排除对象外，你可以自由使用、修改和分发本软件，但分发衍生作品时需以相同许可证开源并提供对应源代码。中文译本见 [LICENSE.zh-CN](LICENSE.zh-CN)（不一致时以英文正本为准）。
