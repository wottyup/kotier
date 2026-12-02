package com.easytier

import androidx.test.ext.junit.runners.AndroidJUnit4
import com.easytier.data.NetworkConfig
import com.easytier.jni.EasyTierJNI
import com.easytier.service.OneClickSessionSnapshot
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import java.net.InetSocketAddress
import java.net.Socket

@RunWith(AndroidJUnit4::class)
class ClashCoexistTest {
    @Test
    fun localSocksConfigParsesInBundledNativeLibrary() {
        val config = NetworkConfig(
            networkName = "coexist-config-test",
            networkSecret = "test-only",
            noTun = true,
            clashSocksPort = 17891,
            listenAddresses = mutableListOf(),
            servers = mutableListOf(),
        )
        val toml = config.toToml()
        assertTrue(toml.contains("socks5_proxy = " + "\"socks5://127.0.0.1:17891\""))
        assertEquals(0, EasyTierJNI.parseConfig(toml))

        config.noTun = false
        config.clashSocksPort = 0
        assertFalse(config.toToml().contains("socks5_proxy"))
    }

    @Test
    fun localSocksListenerStartsWithoutVpn() {
        val port = 17892
        val config = NetworkConfig(
            instanceName = "coexist-listener-test",
            networkName = "coexist-test-only",
            networkSecret = "test-only",
            noTun = true,
            clashSocksPort = port,
            listenAddresses = mutableListOf(),
            servers = mutableListOf(),
        )
        assertEquals(0, EasyTierJNI.runNetworkInstance(config.toToml()))
        try {
            repeat(30) {
                try {
                    Socket().use { socket ->
                        socket.connect(InetSocketAddress("127.0.0.1", port), 300)
                        socket.soTimeout = 1000
                        socket.getOutputStream().write(byteArrayOf(5, 1, 0))
                        val response = ByteArray(2)
                        assertEquals(2, socket.getInputStream().read(response))
                        assertEquals(5, response[0].toInt())
                        assertEquals(0, response[1].toInt())
                    }
                    return
                } catch (_: java.net.ConnectException) {
                    Thread.sleep(200)
                }
            }
            fail("本机 SOCKS5 端口未监听")
        } finally {
            EasyTierJNI.stopAllInstances()
        }
    }

    @Test
    fun oneClickSessionKeepsNoTunMode() {
        val config = NetworkConfig(
            networkName = "coexist-test-only",
            networkSecret = "test-only",
            noTun = true,
            clashSocksPort = 17891,
        )
        val snapshot = OneClickSessionSnapshot.fromConfig(config)
        val restored = OneClickSessionSnapshot.fromJson(JSONObject(snapshot.toJson().toString()))
            .toNetworkConfig()
        assertTrue(restored.noTun)
        assertEquals(17891, restored.clashSocksPort)
        assertTrue(restored.toToml().contains("socks5_proxy"))
    }

    @Test
    fun savedSocksPortForcesNoTunForLegacyConfig() {
        val config = NetworkConfig.fromJson(JSONObject().apply {
            put("network_name", "coexist-test-only")
            put("no_tun", false)
            put("clash_socks_port", 17891)
        })
        assertTrue(config.noTun)
        assertTrue(config.toToml().contains("no_tun = true"))
        assertTrue(config.toToml().contains("socks5_proxy"))
        assertEquals(true, config.toJson()["no_tun"])
    }

    @Test
    fun coexistModeMovesOnlyDefaultListenerPorts() {
        val config = NetworkConfig(
            noTun = true,
            clashSocksPort = 17891,
            listenAddresses = mutableListOf(
                "tcp://0.0.0.0:11010",
                "udp://0.0.0.0:11010",
                "tcp://127.0.0.1:19000",
            ),
        )
        val toml = config.toToml()
        assertTrue(toml.contains("tcp://0.0.0.0:11011"))
        assertTrue(toml.contains("udp://0.0.0.0:11011"))
        assertTrue(toml.contains("tcp://127.0.0.1:19000"))
        assertFalse(toml.contains("tcp://0.0.0.0:11010"))
    }
}
