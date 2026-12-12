package dev.featheros.client.network

import kotlinx.coroutines.runBlocking
import org.junit.Test

class UpgradeContract {
    @Test
    fun oldClientPairsAndTransfers() = runBlocking {
        val server = "http://127.0.0.1:18187"
        val client = FeatherApiClient()
        check(client.probeHealth(server)?.status == "ok")
        val phone = client.pairDevice(server, DeviceTokenRequest(
            username = "owner", password = "household-test-password", deviceName = "previous-android"
        )).getOrThrow()
        check(phone.scopes.contains("files"))
        val bytes = "offline fixture".toByteArray()
        client.uploadSyncFile(server, phone.token, "previous-android", "Camera", "test.txt",
            FeatherApiClient.sha256Hex(bytes), bytes).getOrThrow()
        client.listFiles(server, phone.token, "/Backups/previous-android/Camera").getOrThrow()
        Unit
    }
}
