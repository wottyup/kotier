package com.easytier.backend.jni

import com.easytier.data.NetworkConfig
import java.net.BindException
import java.net.DatagramSocket
import java.net.InetSocketAddress
import java.net.ServerSocket

private fun canBindTcp(host: String, port: Int): Boolean = try {
    ServerSocket().use { socket ->
        socket.reuseAddress = true
        socket.bind(InetSocketAddress(host, port))
    }
    true
} catch (_: BindException) {
    false
}

private fun canBindUdp(port: Int): Boolean = try {
    DatagramSocket(null).use { socket ->
        socket.bind(InetSocketAddress("0.0.0.0", port))
    }
    true
} catch (_: BindException) {
    false
}

internal fun NetworkConfig.startupToml(): String {
    if (!noTun || clashSocksPort !in 1024..65535) return toToml()
    val customPorts = listenAddresses.filterNot {
        it == "tcp://0.0.0.0:11010" || it == "udp://0.0.0.0:11010"
    }.mapNotNull { it.substringAfterLast(':').toIntOrNull() }.toSet()
    fun socksAvailable(port: Int) = port !in customPorts && canBindTcp("127.0.0.1", port)
    if (!socksAvailable(clashSocksPort)) {
        val alternative = (17891..17910).firstOrNull { it != clashSocksPort && socksAvailable(it) }
        val hint = alternative?.let { "本系统 Kotier 和代理内网节点请都改为 $it" }
            ?: "请为本系统 Kotier 和代理的内网节点另选相同的空闲端口"
        throw BindException("SOCKS5 端口 $clashSocksPort 已占用，$hint")
    }
    val defaultTcp = "tcp://0.0.0.0:11010" in listenAddresses
    val defaultUdp = "udp://0.0.0.0:11010" in listenAddresses
    if (!defaultTcp && !defaultUdp) return toToml()
    val listenerPort = (11011..11030).firstOrNull { port ->
        port != clashSocksPort && port !in customPorts &&
            (!defaultTcp || canBindTcp("0.0.0.0", port)) && (!defaultUdp || canBindUdp(port))
    } ?: throw BindException("默认组网端口 11011–11030 均不可用，请修改监听地址")
    return toToml(listenerPort)
}
