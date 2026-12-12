package dev.featheros.client.network

import com.google.gson.annotations.SerializedName

data class DiscoveredServer(
    val name: String,
    val host: String,
    val port: Int,
    val url: String,
)

enum class RouteKind { LAN, VPN, OFFLINE }

data class ActiveEndpoint(
    val url: String,
    val routeKind: RouteKind,
    val version: String? = null,
)

data class DeviceTokenRequest(
    val username: String,
    val password: String,
    val totpCode: String? = null,
    val deviceName: String,
    val platform: String = "android",
)

data class DeviceTokenResponse(
    val deviceId: Long,
    val deviceName: String,
    val platform: String,
    val token: String,
    val tokenPrefix: String,
    val scopes: List<String> = emptyList(),
)

data class TelemetrySnapshot(
    val ts: Long = 0,
    val host: HostInfo = HostInfo(),
    val cpu: CpuStats = CpuStats(),
    val memory: MemoryStats = MemoryStats(),
    val load: List<Double> = emptyList(),
    val disks: List<DiskStats> = emptyList(),
    val network: NetworkStats = NetworkStats(),
    val temperatures: List<TemperatureReading> = emptyList(),
)

data class HostInfo(
    val hostname: String = "Feather OS",
    val os: String = "",
    val cpuModel: String = "",
    val logicalCores: Int = 0,
    val uptimeSecs: Long = 0,
)

data class CpuStats(
    val usage: Float = 0f,
    val perCore: List<Float> = emptyList(),
    val frequencyMhz: Long = 0,
    val temperature: Float? = null,
)

data class MemoryStats(
    val total: Long = 0,
    val used: Long = 0,
    val available: Long = 0,
)

data class DiskStats(
    val name: String = "",
    val mountPoint: String = "",
    val fileSystem: String = "",
    val total: Long = 0,
    val available: Long = 0,
)

data class NetworkStats(
    val rxBps: Long = 0,
    val txBps: Long = 0,
    val primary: String? = null,
    val interfaces: List<InterfaceStats> = emptyList(),
)

data class ContainerInfo(
    val id: String = "",
    val name: String = "",
    val image: String = "",
    val state: String = "",
    val status: String = "",
    val project: String? = null,
)

data class ZfsOverview(
    val zfsAvailable: Boolean = false,
    val pools: List<ZfsPool> = emptyList(),
)

data class ZfsPool(
    val usage: PoolUsage = PoolUsage(),
    val scrubbing: Boolean = false,
    val mountpoint: String? = null,
)

data class PoolUsage(
    val name: String = "",
    val size: Long = 0,
    val allocated: Long = 0,
    val free: Long = 0,
    val health: String = "ONLINE",
)

data class TrustSummaryResponse(
    val overall: String = "warn",
    val items: List<TrustItem> = emptyList(),
)

data class TrustItem(
    val id: String = "",
    val label: String = "",
    val state: String = "warn",
    val detail: String = "",
)

data class SyncFileManifest(
    val relPath: String,
    val size: Long,
    val mtime: Long? = null,
    /** Empty = let the server decide from size + time (it asks via needHash if unsure). */
    val sha256: String = "",
)

data class SyncCheckRequest(
    val deviceId: String,
    val targetFolder: String,
    val files: List<SyncFileManifest>,
)

data class SyncCheckResponse(
    val targetRoot: String = "",
    val checkedCount: Int = 0,
    val upToDateCount: Int = 0,
    val missingOrModified: List<String> = emptyList(),
    val repairable: List<String>? = null,
    /** Same size on the server but a different time: send the SHA-256 for these. */
    val needHash: List<String>? = null,
    /** Bytes the server already holds for partly uploaded files. */
    val partial: Map<String, Long>? = null,
)

data class InboxUploadResponse(
    val stored: Boolean = false,
    val path: String = "",
    val bytes: Long = 0,
)

data class HealthResponse(
    val status: String = "",
    val version: String = "0.1.0",
    @SerializedName("agent") val agent: String? = null,
)

data class InterfaceStats(
    val name: String = "",
    val addresses: List<String> = emptyList(),
)

data class TemperatureReading(
    val label: String = "",
    val celsius: Float = 0f,
)

/** A device you can PeerDrop to (`GET /api/v1/peerdrop/devices`). */
data class PeerDevice(
    val id: Long = 0,
    val deviceName: String = "",
    val platform: String = "",
    val lastSeenAt: Long? = null,
    val online: Boolean = false,
)

data class PeerDevicesResponse(
    val devices: List<PeerDevice> = emptyList(),
)

data class PeerTransfer(
    val id: Long = 0,
    val fromName: String = "",
    val toDevice: Long = 0,
    val toName: String = "",
    val fileName: String = "",
    val size: Long = 0,
    val createdAt: Long = 0,
    val deliveredAt: Long? = null,
)

data class FileEntry(
    val name: String = "",
    val path: String = "",
    val kind: String = "file",
    val size: Long = 0,
    val modified: Long = 0,
    val mime: String? = null,
)

data class FileListing(
    val path: String = "/",
    val parent: String? = null,
    val entries: List<FileEntry> = emptyList(),
    val total: Long = 0,
    val available: Long = 0,
)
