# v2rayNG、Clash 与 Kotier 共存教程

让 v2rayNG 或 Clash 负责手机外网代理，让 Kotier 通过本机 SOCKS5 入口转发 EasyTier 内网流量。两种代理选一种使用即可。

## 先设置 Kotier

1. 打开要加入 EasyTier 网络的配置，开启**无 TUN 模式**。
2. 在“Clash 共存 SOCKS5 端口”填写 `17891`，保存并启动网络。
3. 允许 Kotier 在后台运行，并关闭系统对 Kotier 的电池优化，避免手机息屏后 SOCKS5 端口被系统限制。

SOCKS5 地址是 `127.0.0.1:17891`，仅供本机应用连接。

## 方案 A：v2rayNG

1. 在**设置 → VPN 是否绕过局域网**中选择**不绕过**。
2. 在配置列表新增一个 SOCKS 节点：别名 `KotierLAN`，地址 `127.0.0.1`，端口 `17891`；用户名和密码留空。保存即可，**不要把它选为当前外网节点**。
3. 打开**路由设置**，新增规则并放在规则列表第一条：
   - `ip`：填写你的 EasyTier 网段，例如 `10.126.126.0/24`
   - `network`：选择 `tcp`
   - `outboundTag`：选择 `KotierLAN`
4. 保持原来的外网节点为当前节点，重启 v2rayNG 连接。

## 方案 B：Clash

在 Clash 当前使用的配置中，将以下 SOCKS5 节点加入已有的 `proxies` 列表，并将分流规则加入已有的 `rules` 列表，放在 `MATCH` 之前：

```yaml
proxies:
  - name: Kotier-LAN
    type: socks5
    server: 127.0.0.1
    port: 17891

rules:
  - IP-CIDR,10.126.126.0/24,Kotier-LAN,no-resolve
```

如果配置中已有 `proxies` 或 `rules`，只添加对应列表项，勿重复创建顶层键。将 `10.126.126.0/24` 替换为实际 EasyTier 网段。Clash 中保持自动路由系统流量，关闭“绕过私有网络”；在访问控制中排除 Kotier 应用，避免 EasyTier 自身的服务器连接被代理回环。订阅更新后检查自定义节点和规则是否仍保留。

## 注意事项

- Android 同一时间只能由一个 VPN 应用接管系统流量。v2rayNG 和 Clash 的 VPN 模式不要同时开启；切换时先断开当前 VPN。
- v2rayNG 方案已用手机实测：外网检测返回 HTTP 204，内网 Web 服务返回 HTTP 200，Chrome 访问内网的连接日志命中 `KotierLAN`。
- SOCKS5 分流适用于 TCP。UDP、ICMP 和局域网广播发现不保证可用。
- 如果规则已设置但内网超时，先确认 Kotier 仍在运行且 `17891` 可连接，再检查后台运行限制、规则网段和代理应用日志。
