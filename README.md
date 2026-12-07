# 小区租售比日度监测台（HomeViewer · Tauri v2 跨平台桌面版）

基于 **Tauri v2（Rust + Windows WebView2 / macOS WKWebView）** 构建的零 Python 原生桌面应用，用于每日无感监测全国 600+ 城市指定住宅与公寓小区的**毛/净年化租售比**、挂牌单价分布、区域横向对比与历史走势。

## 核心架构（零 Python · 跨平台）

- **原生单文件桌面程序（Windows & macOS）**：
  - **原生系统 WebView 窗口**：直接内嵌液态玻璃（Liquid Glass）前端资源，支持亮/暗/跟随系统三态切换 + 6 套主流官方配色（Tailwind CSS v4 / Apple HIG / Stripe / Catppuccin / Nord / Rosé Pine），实时同步窗口暗/亮模式。
  - **静态 SQLite 3（WAL）**：通过 `rusqlite (bundled)` 读写本地 `home_viewer.db`（便携模式保存在目录 `data/`，安装版自动存于系统用户应用数据目录），零外部运行库依赖。
  - **七大数据源分平台串行采集引擎（支持自由切换、主备补缺、多源融合与本地 Cookie 登录态）**：纯 Rust 实现 **房天下（623 城）**、**幸福里（`m.xflapp.com` 零验证码全国纯 JSON 接口，售/租/基准全支持）**、**917房产网（252 城，海西/福州/厦门等含麦田与个人房东）**、**我爱我家移动（京沪杭宁苏津太锡昌常 10 城，直营+相寓）**、**贝壳找房（`ke.com` 138 城，粘贴本机浏览器登录 Cookie 解锁全量挂牌）**、**安居客移动（623 城售/租/基准）**、**58同城移动（623 城售/租替补源）** 及 **链家/贝壳公开体量接口**。各平台独立串行泳道（零同站并发 + +15%~+45% 随机抖动间隔；安居客与 58 共享 3.8s+ 礼貌锁与批量限额），内置跨源去重、首屏推荐区隔离、当日正常快照保护及遇风控自动熔断，绝不自动读取浏览器 Cookie 库、绝不绕过任何验证码或登录墙。
  - **灵活策略编排、实时健康遥测与本地 Cookie 配置**：支持 `智能主备补缺（默认）`、`多源融合校核` 及任意单源切换；顶栏实时显示源熔断/降级/Cookie 过期状态，弹窗内支持自定义优先级、本地 Cookie 粘贴/清除/一键实测连通性，以及全源实时探活对比。
  - **高精度统计分析**：经纪人近似重复铺房合并、Tukey IQR 异常值过滤、室数/面积/标题细分、毛/净双口径实时试算与历史回算。
  - **Windows 原生无黑窗定时同步**：`HomeViewerDailySync` 计划任务直接调用 `home-viewer.exe --sync-silent`（GUI 子系统零控制台弹窗，每日 `09:30` + 开机幂等补采，支持休眠补跑）。

## 安装与使用

1. **直接下载预编译安装包（推荐）**
   - 前往本仓库 **Releases** 页面下载对应系统版本：
     - **Windows (x64)**：`HomeViewer_*_windows-x64-setup.exe`（NSIS 安装版）、`.msi` 或 `-portable.exe`（绿色便携版）
     - **macOS (Apple Silicon / Intel)**：`HomeViewer_*_macos-arm64.dmg` / `macos-x64.dmg`（如首次打开提示未公证，执行 `xattr -cr /Applications/HomeViewer.app` 即可）
   - Windows 用户也可在应用左下角点击「**快捷键**」（或按 `?`）一键添加至开始菜单或桌面。
2. **命令行常用指令**
   ```powershell
   # 启动原生桌面窗口
   .\home-viewer.exe

   # 静默执行当日幂等采集（计划任务默认调用，零黑框）
   .\home-viewer.exe --sync-silent

   # 强制重新采集今日数据（可指定临时覆盖策略：auto_fallback / multi_merge / fang / xingfuli / 917fc / 5i5j / beike / anjuke / wuba）
   .\home-viewer.exe --sync --force
   .\home-viewer.exe --sync --force --source xingfuli
   .\home-viewer.exe --sync --force --source multi_merge

   # 实时探活对比指定城市小区的全部数据源（不写入数据库）
   .\home-viewer.exe --probe-sources --city 福州 --keyword 中海寰宇
   .\home-viewer.exe --probe-sources --city 北京 --keyword 望京西园

   # 可选：以纯 Rust 启动本地 HTTP 预览服务（默认 http://127.0.0.1:8765）
   .\home-viewer.exe --serve --port 8765

   # 管理 Windows 计划任务与快捷方式
   .\home-viewer.exe --schedule install --time 09:30
   .\home-viewer.exe --install-shortcut --start-menu --desktop
   ```

## 目录结构

```text
├── .github/workflows/        # GitHub Actions CI & Windows/macOS 自动打包发布
├── assets/home_viewer.ico    # 多分辨率液态玻璃专属图标
├── frontend/                 # 纯原生 HTML / CSS / JS 液态玻璃界面（构建时内嵌）
└── src-tauri/                # Rust + Tauri v2 源码与测试
    ├── Cargo.toml
    ├── tauri.conf.json
    ├── icons/                # 跨平台图标集（PNG + ICO）
    ├── data/                 # 内嵌 600+ 城市词表与福州 50 盘预置清单
    ├── src/                  # config / models / db / analytics / fang / xingfuli / fc917 / five_i_five_j / beike / anjuke / wuba / lianjia / sources / service / scheduler / shortcuts / http_server / lib / main
    └── tests/                # Rust 单元、集成与 103 盘回放一致性测试
```

## 从源码重新构建与测试

需本机安装 Rust 工具链（Windows 需 MSVC + WebView2；macOS 需 Xcode Command Line Tools）：

```bash
cd src-tauri
cargo test
cargo build --release
```

使用 GitHub Actions 自动发布新版本：

```bash
git tag v0.1.0
git push origin v0.1.0
```
