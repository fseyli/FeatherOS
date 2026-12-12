package dev.featheros.client

import com.google.gson.Gson
import dev.featheros.client.network.FeatherApiClient
import dev.featheros.client.network.ServerDiscovery
import dev.featheros.client.network.SyncCheckResponse
import dev.featheros.client.network.TelemetrySnapshot
import dev.featheros.client.security.TokenStore
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class FeatherClientUnitTest {
    @Test
    fun remoteLossIsRepairedButDeletionsAndOlderServersArePreserved() {
        val old = SyncCheckResponse(missingOrModified = listOf("gone", "trashed", "changed"))
        assertEquals(emptySet<String>(), dev.featheros.client.workers.repairCandidates(old))
        val current = old.copy(repairable = listOf("gone", "unknown"))
        assertEquals(setOf("gone"), dev.featheros.client.workers.repairCandidates(current))
    }

    @Test
    fun normalizesServerUrlsCleanly() {
        assertEquals("http://192.168.1.42:8080", ServerDiscovery.normalizeUrl("192.168.1.42"))
        assertEquals("http://100.80.12.5:8080", ServerDiscovery.normalizeUrl("100.80.12.5:8080/"))
        assertEquals("https://nas.example.com", ServerDiscovery.normalizeUrl("https://nas.example.com/"))
        assertNull(ServerDiscovery.normalizeUrl("   "))
    }

    @Test
    fun sanitizesDeviceIdsForSyncPaths() {
        assertEquals("google-pixel-9-pro", TokenStore.sanitizeDeviceId("Google Pixel 9 Pro"))
        assertEquals("android-device", TokenStore.sanitizeDeviceId("///"))
    }

    @Test
    fun computesSha256AndParsesFeatherTelemetryJson() {
        val digest = FeatherApiClient.sha256Hex("feather-os".toByteArray(Charsets.UTF_8))
        assertEquals(64, digest.length)

        val json = """
            {
              "ts": 1733100000000,
              "host": { "hostname": "feather-home", "logicalCores": 8, "uptimeSecs": 3600 },
              "cpu": { "usage": 21.5, "frequencyMhz": 3200, "temperature": 46.0 },
              "memory": { "total": 16000000000, "used": 6000000000, "available": 10000000000 },
              "network": { "rxBps": 512000, "txBps": 128000, "primary": "eth0" }
            }
        """.trimIndent()
        val snap = Gson().fromJson(json, TelemetrySnapshot::class.java)
        assertEquals("feather-home", snap.host.hostname)
        assertEquals(21.5f, snap.cpu.usage, 0.01f)
        assertEquals(512000L, snap.network.rxBps)

        val syncResp = Gson().fromJson(
            """{"targetRoot":"/Backups/pixel/Camera","checkedCount":3,"upToDateCount":2,"missingOrModified":["DCIM/IMG_3.jpg"]}""",
            SyncCheckResponse::class.java,
        )
        assertEquals(1, syncResp.missingOrModified.size)
        assertEquals("DCIM/IMG_3.jpg", syncResp.missingOrModified.first())
    }

    @Test
    fun peerDropNamesRoundTrip() {
        for (name in listOf("IMG_2041.HEIC", "café note.txt", "a+b&c (1).pdf")) {
            val encoded = dev.featheros.client.network.FeatherApiClient.encodeName(name)
            assertEquals(false, encoded.contains(" "))
            assertEquals(name, dev.featheros.client.network.FeatherApiClient.decodeName(encoded))
        }
        val inbox = Gson().fromJson(
            """[{"id":7,"fromName":"ALEX-PC","toDevice":2,"toName":"Pixel 9","fileName":"x.pdf","size":10,"createdAt":1,"deliveredAt":null}]""",
            Array<dev.featheros.client.network.PeerTransfer>::class.java,
        )
        assertEquals("ALEX-PC", inbox[0].fromName)
        assertEquals(null, inbox[0].deliveredAt)
    }
}
