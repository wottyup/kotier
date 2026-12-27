<div align="center">

<img src="desktop/public/app-logo.png" width="88" alt="Kotier Logo" />

# Kotier

**让远方的设备，像在同一个局域网。**

基于 [EasyTier](https://github.com/EasyTier/EasyTier) 的 Android 与 Windows 异地组网客户端。
管理网络配置、连接远程设备、查看节点状态，也能通过联机码快速加入同一个网络。

[项目网站](https://k.wotty.app) · [下载与发布记录](https://github.com/wottyup/kotier/releases) · [版本记录](版本记录.md) · [反馈问题](https://github.com/wottyup/kotier/issues)

</div>

## 可以做什么

- **异地组网**：通过 EasyTier 连接不同网络中的设备，使用虚拟 IP 访问远程服务。
- **网络配置管理**：创建、编辑、保存和导入多套配置，按需启动或停止网络。
- **一键联机**：创建房间并分享联机码，其他设备输入编码即可加入。
- **节点状态查看**：查看本机虚拟 IP、在线设备、连接信息和实时流量。
- **入口服务器管理**：浏览社区公共节点，收藏常用服务器并用于网络配置。
- **界面与日常使用**：支持浅色、深色主题；Windows 版提供系统托盘、开机启动、自动回连和应用内更新入口。

## 支持平台

| 平台 | 技术栈 | 当前说明 |
| --- | --- | --- |
| Android | Kotlin、Jetpack Compose、JNI | Android 8.0 及以上，当前默认构建 `arm64-v8a` |
| Windows | Vue 3、TypeScript、Vite、Tauri 2、Rust FFI | 当前提供 x64 桌面工程，运行依赖 WebView2 |

两端都使用 EasyTier 组网核心，并通过各自的平台适配层调用。浏览器开发预览用于调整 Windows 版界面，真实组网需在 Tauri 窗口或安装版中运行。

Android 与 Windows 分别维护应用版本；测试包和正式包的核心版本可能不同，请以对应安装包的发布说明为准。

## 开始使用

1. 安装对应平台的 Kotier，进入网络配置页面新建配置。
2. 在需要互联的设备上填写相同的**网络名称和网络密钥**，配置入口服务器。
3. 启动网络。Android 普通组网模式需要允许 VPN 连接；Windows 使用虚拟网卡时需要管理员授权。
4. 等待获得虚拟 IP，在节点列表中查看其他设备，使用对方的虚拟 IP 访问网页、远程桌面或文件服务。

也可以进入**联机**页面，由一台设备创建房间，其他设备使用联机码加入。

### Android 与代理共存

- **单独使用 Kotier**：关闭无 TUN 模式，由 Kotier 建立 VPN 虚拟网卡。
- **与 v2rayNG 或 Clash 共存**：开启无 TUN 模式，为 Kotier 设置独立的本机 SOCKS5 端口，再在代理软件中把 EasyTier 网段分流到该入口。

SOCKS5 端口由 Kotier 提供，不是代理软件的外网代理端口。仅开启无 TUN 不会自动为其他应用建立虚拟网络路由。具体步骤见 [v2rayNG、Clash 与 Kotier 共存教程](代理与Kotier共存配置教程.md)。

### Windows 开机启动与自动回连

在设置中同时启用**开机启动**和**自动回连**后，Windows 用户登录时恢复上次主动连接且仍存在的网络配置。手动断开或删除配置后不再恢复。此功能在用户登录后运行。关闭主窗口会隐藏到系统托盘，可通过托盘恢复窗口或退出程序。

## 手机端预览

<img src="images/phone.png" width="320" alt="Kotier Android 网络页面" />

## 配置导入

支持导入兼容的 JSON 和 TOML 网络配置：

- **JSON**：兼容 QtEasyTier 配置导出格式。
- **TOML**：兼容 EasyTier 官方配置格式。

导入后请核对网络名称、密钥、虚拟 IP、监听端口和入口服务器。部分平台专属选项以客户端实际支持范围为准。

## 源码结构

```text
.
├── android/                 # Android 客户端与 Gradle 工程
├── backend/                 # 共享协议、数据模型与 Android 后端模块
├── desktop/                 # Vue + TypeScript + Tauri Windows 客户端
│   ├── src/                 # 页面、组件与前端交互
│   ├── src-tauri/           # Rust、本机核心调用与安装器
│   └── runtime/             # 本机 Windows 运行库，需另行准备，Git 忽略
├── deploy/                  # 更新接口等部署配置
├── images/                  # 项目展示图片
├── .github/workflows/       # Android 构建与发布流程
├── 代理与Kotier共存配置教程.md
└── 版本记录.md
```

本地安装包归档、依赖缓存、Windows 运行库和签名材料按忽略规则管理。Android 和 Windows 使用 [EasyTier v2.7.2](https://github.com/EasyTier/EasyTier/releases/tag/v2.7.2)。Android 的 ARM64 原生库随仓库提供，[重建步骤](backend/BACKEND_INTEGRATION_GUIDE.md)见后端接入文档。

Android 与 Windows 安装包统一放在同一条 GitHub Release 中。发布标签标识整次发布，两端版本号分别从 APK、EXE 文件名识别，不要求相同。

## Android 开发与构建

准备 JDK 17、Android SDK 35，可使用 Android Studio 打开 `android/`。在 `android/local.properties` 配置本机 SDK 路径，或使用 Android Studio 生成该文件。

在仓库根目录打开 PowerShell：

```powershell
cd android
.\gradlew.bat assembleDebug
```

共存测试变体：

```powershell
.\gradlew.bat assembleDebug -PkotierCoexistTest=true
```

共存测试变体使用独立的应用包名，可以与普通版并存；当前构建脚本会在共存 Debug 构建结束后更新下一次的开发序号。版本配置见 [android/version.properties](android/version.properties)。

公开测试版使用原应用名称 Kotier、原包名与正式签名，并在节点列表提供无 TUN 与 SOCKS5 设置。`releaseChannel=beta`、`betaSequence=2` 对应 `4.2.48-beta.2`；`versionCode` 独立递增，后续正式版同样需要更高的版本代码。

Release 构建需要先准备自己的签名文件，并参照 [签名配置示例](android/keystore.properties.example) 创建 `android/keystore.properties`，然后运行：

```powershell
.\gradlew.bat assembleRelease
```

APK 输出位于 `android/app/build/outputs/apk/`。覆盖安装要求应用包名和签名一致，且 `versionCode` 符合 Android 的升级要求。

## Windows 开发与构建

准备 Node.js 22.12+、pnpm、Rust MSVC 工具链、Visual Studio C++ 构建工具及 WebView2。

桌面端依赖通过 **pnpm workspace** 管理。将仓库放入工作区，并在工作区根目录的 `pnpm-workspace.yaml` 中加入桌面工程路径。例如仓库目录名为 `kotier`：

```yaml
packages:
  - 'kotier/desktop'
```

以下命令均在该工作区根目录执行：

```powershell
pnpm install
pnpm --filter kotier-desktop-web dev
```

浏览器打开 `http://127.0.0.1:1420/`，修改 Vue、TypeScript 或 CSS 后即可热更新。浏览器预览使用本地示例数据。

按[桌面端构建说明](desktop/README.md#重建修复后的-easytier-核心)从 EasyTier v2.7.2 生成带服务心跳的 DLL，然后在 `desktop/runtime/` 准备以下运行库：

```text
easytier_ffi.dll
wintun.dll
Packet.dll
WinDivert64.sys
```

结束浏览器预览的开发进程后，启动 Tauri 开发窗口；该命令会自动启动 Vite：

```powershell
pnpm --filter kotier-desktop-web tauri:dev
```

构建 Windows 安装包：

```powershell
pnpm --filter kotier-desktop-web tauri:build
```

Windows x64 本机默认构建后，请运行“下载”目录里带时间戳的安装包。GitHub 发布文件位于 `desktop/src-tauri/target/release/bundle/nsis/`。更多说明见 [Windows 桌面端文档](desktop/README.md)。

## 文档与相关项目

- [版本记录](版本记录.md)
- [代理共存配置教程](代理与Kotier共存配置教程.md)
- [Android 前端开发指南](android/FRONTEND_DEVELOPMENT_GUIDE.md)
- [Windows 桌面端说明](desktop/README.md)
- [正式签名说明](android/RELEASE_SIGNING_PLAN.md)
- [EasyTier](https://github.com/EasyTier/EasyTier)：Kotier 使用的组网核心

## 问题反馈

请在 [Issues](https://github.com/wottyup/kotier/issues) 中附上客户端版本、系统版本、核心版本、使用模式、复现步骤和相关日志。提交日志或配置前，请隐藏网络密钥及其他私人信息。
