package com.ardia.sync

import com.ardia.sync.core.SyncKeys
import com.ardia.sync.core.SyncVault
import java.util.Base64
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RelaySyncStorageTest {
    @Test
    fun relayUrlsAreJudgedByTheirParsedHost() {
        for (url in listOf(
            "https://sync.ardia.dev",
            "https://sync.ardia.dev/",
            "http://127.0.0.1:4321",
            "http://localhost:4321",
            "http://10.0.2.2:4321",
        )) {
            assertTrue(url, RelaySyncClient.isAllowedRelayUrl(url))
        }
        for (url in listOf(
            "https://?x",
            "https://user@sync.ardia.dev",
            "http://127.0.0.1:@example.com",
            "http://localhost:80@relay.example",
            "http://localhost.example:4321",
            "http://sync.ardia.dev",
            "http://192.168.1.5:4321",
        )) {
            assertFalse(url, RelaySyncClient.isAllowedRelayUrl(url))
        }
    }

    @Test
    fun ed25519MatchesRfc8032Vector1() {
        val seed = hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")
        val expectedPub = hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a")
        val expectedSig = hex(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155" +
                "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
        )
        assertArrayEquals(expectedPub, RelayEd25519.publicKey(seed))
        assertArrayEquals(expectedSig, RelayEd25519.sign(seed, ByteArray(0)))
    }

    @Test
    fun relayStoragePushesAndReadsSealedVaultFiles() {
        val server = MockWebServer()
        val stored = mutableMapOf<String, ByteArray>()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.path ?: return MockResponse().setResponseCode(404)
                return when {
                    path.endsWith("/hello") -> MockResponse().setBody(
                        JSONObject()
                            .put("relay_url", server.url("/").toString().trimEnd('/'))
                            .put("log_epoch", 1)
                            .put("key_epoch", 1)
                            .put("scopes", JSONObject())
                            .toString(),
                    )
                    path.contains("/ops") && request.method == "POST" -> {
                        val fid = request.getHeader("x-ardia-file-id")!!
                        stored[fid] = request.body.readByteArray()
                        MockResponse().setResponseCode(201).setBody(
                            JSONObject().put("already_have", false).put("server_seq", stored.size).put("file_id", fid).toString(),
                        )
                    }
                    path.contains("/ops") && request.method == "GET" -> {
                        val ops = JSONArray()
                        var seq = 1
                        for ((fid, bytes) in stored) {
                            ops.put(
                                JSONObject()
                                    .put("server_seq", seq++)
                                    .put("file_id", fid)
                                    .put("device_id", "phone-1")
                                    .put("client_seq", 1)
                                    .put("sha256", RelayEd25519.sha256Hex(bytes))
                                    .put("size_bytes", bytes.size)
                                    .put("key_epoch", 1)
                                    .put("created_at_ms", 1000)
                                    .put("inline_b64", Base64.getEncoder().encodeToString(bytes)),
                            )
                        }
                        MockResponse().setBody(
                            JSONObject()
                                .put("log_epoch", 1)
                                .put("head_seq", stored.size)
                                .put("floor_seq", 0)
                                .put("snapshot_seq", 0)
                                .put("server_time_ms", 1000)
                                .put("has_more", false)
                                .put("ops", ops)
                                .toString(),
                        )
                    }
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        try {
            val keys = SyncKeys(ByteArray(32) { (it + 1).toByte() })
            val client = RelaySyncClient(
                baseUrl = server.url("/").toString(),
                chainTag = keys.chainTag,
                deviceId = "phone-1",
                deviceSeed = RelayEd25519.generateSeed(),
            )
            val vault = SyncVault(RelaySyncStorage(client), keys)
            val fileId = vault.write("app", "{\"v\":1,\"kind\":\"log\"}".toByteArray())
            val listing = vault.read("app", emptySet())
            assertEquals(1, listing.files.size)
            assertEquals(fileId, listing.files[0].id)
            assertEquals("{\"v\":1,\"kind\":\"log\"}", String(listing.files[0].payload))
            assertTrue(listing.present.contains(fileId))
        } finally {
            server.shutdown()
        }
    }

    private fun hex(input: String): ByteArray =
        ByteArray(input.length / 2) { i -> input.substring(i * 2, i * 2 + 2).toInt(16).toByte() }
}
