# 发布与版本管理

## 版本号规则

- 采用语义化版本 `主.次.修订`（MAJOR.MINOR.PATCH），版本号唯一来源是 `Cargo.toml` 的 `version`。
- `1.x` 正式版：同主版本内保持与 Android 端协议 v2 的互通；协议不兼容变更时升主版本。
- 此前的 `0.x` 为验证/预览阶段，历史记录见 CHANGELOG。
- Git 标签格式：`v<版本>`，例如 `v1.1.0`（与 Android 端 audio-sync 仓库的标签风格一致）。

## 每次发布流程

1. 更新 `Cargo.toml` 中的 `version`（如 `1.1.0` → `1.1.1`）。
2. 更新用户向 `CHANGELOG.md`（保持简短：新增功能 / 修复 / 注意与限制），必要时同步 `README.md` 与 `README.zh-CN.md` 的版本与说明。
3. 验证：
   - `cargo test`（单元测试 + 协议互操作测试）；
   - `cargo build --release --bin audio-sync` 后运行 `audio-sync --selftest all`（同机回环自检，覆盖 4 档音质）；
   - 人工检查：界面启动、接收端/发送端按钮状态、发现列表与指标显示（见 docs/ARCHITECTURE.md 的"测试与验证"）。
4. 构建发布包：Windows 运行 `scripts/build-windows.ps1`，Linux 运行 `scripts/build-linux.sh`，产物位于 `dist/`（已 gitignore，不提交）；也可以推送 `v<版本>` 标签，由 `.github/workflows/release.yml` 在 CI 中构建 Windows 与 Linux 全部产物并自动创建 Release（发布说明放在 `.github/release-notes/v<版本>.md`）。
5. 提交并打标签：`git add -A && git commit -m "release: v<版本>" && git tag v<版本>`。
6. 如需对外发布，再推送提交与标签到远端仓库；Release 只保留安装产物，不带构建目录与源码包。

## 产物命名

- Windows：`dist/audio-sync-v<版本>-windows-x64.exe`（单文件可执行文件）。
- Linux（`scripts/build-linux.sh`）：
  - `dist/audio-sync-v<版本>-linux-x86_64.tar.gz`（二进制 + `.desktop` + 图标 + `install.sh`）
  - `dist/audio-sync_<版本>_amd64.deb`（Debian / Ubuntu）
  - `dist/audio-sync-<版本>-1.x86_64.rpm`（Fedora / RHEL / openSUSE）
  - `dist/audio-sync-v<版本>-x86_64.AppImage`（通用 AppImage）
  - `dist/audio-sync-desktop-<版本>-1-x86_64.pkg.tar.zst`（Arch Linux / `packaging/linux/arch/PKGBUILD`）
  - `dist/audio-sync-v<版本>-x86_64.flatpak`（Flatpak bundle）

## 构建环境提示（Windows + rustup GNU 工具链）

- 含中文等非 ASCII 字符的工程路径：MinGW 链接器无法在该路径下输出可执行文件，构建脚本会自动把
  `CARGO_TARGET_DIR` 指向 ASCII 目录（默认 `%PUBLIC%\audio-sync-build\target`）。
- `windows-*` 等 crate 使用 raw-dylib，rustc 在 GNU 工具链下需要调用 `dlltool` 与汇编器 `as`。
  部分 GNU 工具链自带的 `dlltool` 未附带 `as.exe`，且其 `--temp-prefix xxx:`（末尾带冒号）在 Windows 下会导致读取临时目标文件失败；
  该环境下需要一个包装版 `dlltool`（显式 `-S <as.exe>`，并把 `--temp-prefix` 末尾冒号换为下划线）放在 `PATH` 最前。
  **推荐改用 MSVC 工具链**（需要 Visual Studio 生成工具），不受非 ASCII 路径与 dlltool 问题影响。
