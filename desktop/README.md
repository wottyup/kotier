# Kotier Windows 桌面端

这是 Windows 桌面测试版 0.7.0-beta.1（基于 EasyTier 2.6.3 的稳定性修复版）。界面用 Vue 3、TypeScript 和 Vite 编写，Tauri 2 负责 Windows 窗口和本机 EasyTier FFI 调用。

Android 与 Windows 在同一 GitHub Release 中提供各自的安装包，版本号分别管理。电脑版按 `Kotier_<版本>_x64-setup.exe` 识别可用更新，并核对 GitHub 提供的文件大小与 SHA-256。

## 开发模式

从 F:\1code 工作区根目录运行：

    pnpm --filter kotier-desktop-web dev

浏览器打开 http://127.0.0.1:1420/，修改 src/ 中的 Vue、TypeScript、CSS 后会自动刷新。浏览器预览使用独立的本地示例数据；不会启动 Windows 虚拟网卡。

需要使用本机 EasyTier 核心时，在另一个终端从工作区根目录运行：

    pnpm --filter kotier-desktop-web tauri:dev

Tauri 窗口使用同一个 Vite 页面并能热更新。启动需要 TUN 的网络时，Windows 会请求管理员权限，授权后的 EasyTier 核心在无窗口的后台进程运行，主窗口保持打开。前台通过本机环回连接读取状态和控制网络；管理员后台退出时会显示错误。EasyTier 核心的启动、停止和状态读取都在阻塞工作线程中执行，避免占住窗口。配置读取 %LOCALAPPDATA%\Wotty\KotierDesktop\ 中的 networks.json 和 servers.json。

## 构建安装版

Windows 上 EasyTier 核心始终运行在独立后台，普通启动、管理员启动和自动回连共用此路径；无 TUN 网络可使用普通权限后台。状态读取或停止无响应时，前台通过独立监控通道结束该后台，确认进程退出后再清空连接状态。异常恢复会停止同一后台内的全部网络，可在窗口内重新运行。

Windows WebView2 使用 Kotier 自己的用户目录，并为普通进程与管理员进程分别保存浏览器数据，避免继承其他程序的 WebView2 目录设置导致提权后窗口初始化失败。网络配置仍保存在原目录。

Node 依赖按根目录的 pnpm-workspace.yaml 管理，并使用 F:\1python\xiangmu\.pnpm-store。需要补齐本地依赖时，从工作区根目录运行 pnpm install。Rust 需要 Windows MSVC 工具链和 Tauri 构建环境。将 Windows 版 easytier_ffi.dll、wintun.dll、Packet.dll、WinDivert64.sys 放到被 Git 忽略的 `desktop/runtime/`，再运行：

    pnpm --filter kotier-desktop-web tauri:build

安装程序生成在 `desktop/src-tauri/target/release/bundle/nsis/`。归档时使用带时间戳的新文件名，保留之前的安装包。安装版依赖系统 WebView2。当前开发版未做真实跨设备组网验收，正式分发前还需检查驱动、管理员授权及端到端连通性。

同版本修复和向前升级默认直接覆盖安装并保留配置。命令行指定目录时，NSIS 的 `/D=目录` 必须放在最后；其后添加其他参数会被当成目录的一部分。安装包会迁移曾被误写为 `Kotier LOG=...` 的默认用户目录。

### 重建修复后的 EasyTier 核心

使用独立的 EasyTier `v2.6.3` 源码目录，提交为 `12a7b5a5c51ae6f2a1230fde48ae19465df59ee8`。`tools/easytier-2.6.3-stability.patch` 修复 UDP 接收等待时持有同步连接表锁的问题，并提供实际网络运行时的心跳；不能仅用未经修复的同版本 DLL 替换。

```powershell
.\desktop\tools\build-stable-core.ps1 -Source <独立源码目录> -Protoc <protoc.exe> -Libclang <libclang目录> -VcLtl <VC-LTL目录> -YyThunks <YY-Thunks目录>
```

脚本使用锁定依赖构建 Windows x64 FFI，将原 DLL 按时间戳备份后更新 `desktop/runtime/easytier_ffi.dll`。完成后再构建桌面安装包。核心源码、工具链和生成的 DLL 都不提交到应用仓库，修复补丁与构建脚本保留在源码中。

## 功能和数据

网络页可导入、编辑、启动和停止配置，查看虚拟 IP、实时流量和内网设备。联机页可创建或加入房间。服务器页可加载社区节点、收藏并加入指定网络。关闭窗口会隐藏到系统托盘，托盘菜单可恢复窗口或退出。设置页可管理开机启动 GUI、自动回连和服务模式。普通启动模式会在 Windows 用户登录后恢复上次主动连接且仍存在的网络配置；使用 TUN 虚拟网卡时可能请求管理员授权。

### 服务模式

1. 在网络页面运行需要开机恢复的配置。
2. 打开设置并启用“服务模式”，允许 Windows 管理员提示。正在运行的网络会交给服务接管。
3. 后续开机由 Windows 自动启动网络服务，无需登录或打开 GUI。退出 Kotier GUI 不会停止服务中的网络；重新打开 GUI 可查看设备、流量以及启停网络。
4. 手动断开后，该网络不会在下次开机恢复。在设置中关闭“服务模式”会停止并移除服务，网络配置仍保留。

服务名为 KotierNetwork，启动类型为“自动”，异常退出后由 Windows 尝试重新启动。服务程序保存在 %ProgramFiles%\KotierNetworkService\，开机恢复配置保存在 %ProgramData%\Kotier\NetworkService\service.json；该目录限制写入权限。服务通过仅允许本机所属用户和管理员访问的命名管道接受控制，不占用新的 TCP 监听端口。安装或移除服务需要管理员权限。

服务每 15 秒检查网络实例状态，并探测最多三个内网节点；网络核心或内网连通性连续异常 60 秒后，服务会重启 EasyTier。修复后的核心另外提供网络线程心跳，心跳超过 15 秒未推进会报告无响应，继续异常 15 秒后触发恢复；不会仅凭仍可读取的旧设备列表判定正常。节点不响应 ping 且隧道收包计数持续不变时，也会进入故障判定。恢复尝试至少间隔 90 秒，避免短暂丢包或单个离线节点导致反复重连。健康检查在独立后台执行，不占用手动断开通道；若巡检卡住关闭请求，手动断开会先结束无响应的网络后台。无 TUN 配置不做内网 ping 检测。手动断开的网络不参与恢复。恢复动作会写入 %ProgramData%\Kotier\NetworkService\network-recovery.log，日志超过 1 MB 后保留一份轮换文件。

服务模式启用后会关闭原有 GUI 登录启动项。联机房间也可通过服务运行，但临时房间不会随开机恢复；需要停止普通网络后再创建或加入房间。覆盖安装时会保留已保存的网络配置，并更新独立保存的服务程序和核心；启用服务模式的设备会短暂断网再恢复。未启用服务模式的设备不会因此创建服务。卸载 Kotier 时会移除已注册的服务。网络密钥仍以 JSON 明文保存，应按本机配置文件管理。

## 连接启动研究（2026-12-03）

EasyTier 2.6.3 / 2.6.4 的官方 EXE、GUI 和 FFI 共用组网核心。默认允许在入口连接和路由同步后使用中继，后台继续尝试 P2P；开启“仅 P2P”会阻止没有直连的目标通过中继通信。路由变化由事件触发同步，源码没有固定等待一分钟的启动步骤。

稳定版先准备 TUN 等本机资源，再注册入口节点。官方 main 的 42f076f2 快照已提前启动入口连接，并在停止前撤回路由；这是后续优化可参考的方向，不能直接保证解决当前环境的全部延迟。

本机相同配置对照中，官方 2.6.4 EXE 约 41.9 秒首次 ping 通目标，约 45.0 秒收到 HTTP 响应；日志中的 TUN 就绪和入口握手分别约在 39 秒、41 秒。其余轮次初始化异常，路由采集也存在输出格式不匹配，不能据此排名不同启动方式的速度。本轮未定位初始化等待的具体系统调用，也未修改应用实现或核心版本。后续应分别测量监听、TUN、入口握手、路由和真实业务响应。

源码参考：[稳定版启动顺序](https://github.com/EasyTier/EasyTier/blob/v2.6.4/easytier/src/instance/instance.rs#L1024)、[中继与直连选择](https://github.com/EasyTier/EasyTier/blob/v2.6.4/easytier/src/peers/peer_manager.rs#L1451)、[main 启停顺序](https://github.com/EasyTier/EasyTier/blob/42f076f2b1e5bdcf2d6db4afc8ec92605a634619/easytier-core/src/instance/lifecycle.rs#L111)。
