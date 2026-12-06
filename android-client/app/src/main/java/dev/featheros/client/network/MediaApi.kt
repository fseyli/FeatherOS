package dev.featheros.client.network

import com.google.gson.Gson
import com.google.gson.annotations.SerializedName
import com.google.gson.reflect.TypeToken
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import java.net.URLEncoder

/**
 * Feather Gallery, Music and Movies over the media API. JSON calls use the
 * device key; pictures, songs and videos load from plain URLs carrying a
 * 12-hour read-only media link (`mt=`), so the image loader and the player
 * need no headers.
 */
class MediaApi(private val http: OkHttpClient = FeatherApiClient.defaultHttpClient(), private val gson: Gson = Gson()) {
    private data class Link(val baseUrl: String, val token: String, val expiresAt: Long)
    private var link: Link? = null
    private val lock = Mutex()

    /** A media-link token for [baseUrl], renewed an hour before it ends. */
    suspend fun linkToken(baseUrl: String, deviceToken: String): String = lock.withLock {
        val now = System.currentTimeMillis() / 1000
        link?.takeIf { it.baseUrl == baseUrl && it.expiresAt - 3600 > now }?.let { return it.token }
        val r = call<TokenResponse>(baseUrl, deviceToken, "POST", "/token", emptyMap<String, Any>(), object : TypeToken<TokenResponse>() {})
        link = Link(baseUrl, r.token, r.expiresAt)
        r.token
    }

    fun url(baseUrl: String, token: String, path: String): String =
        "${baseUrl.trimEnd('/')}/api/v1/media$path${if ('?' in path) '&' else '?'}mt=${URLEncoder.encode(token, "UTF-8")}"

    suspend fun <T> get(baseUrl: String, deviceToken: String, path: String, type: TypeToken<T>): T = call(baseUrl, deviceToken, "GET", path, null, type)

    suspend fun send(baseUrl: String, deviceToken: String, method: String, path: String, body: Any?) {
        call(baseUrl, deviceToken, method, path, body ?: emptyMap<String, Any>(), object : TypeToken<Any?>() {})
    }

    suspend fun <T> call(baseUrl: String, deviceToken: String, method: String, path: String, body: Any?, type: TypeToken<T>): T = withContext(Dispatchers.IO) {
        val b = Request.Builder().url("${baseUrl.trimEnd('/')}/api/v1/media$path").header("Authorization", "Bearer $deviceToken")
        val payload = body?.let { gson.toJson(it).toRequestBody(JSON) }
        when (method) {
            "GET" -> b.get()
            "DELETE" -> b.delete(payload)
            else -> b.method(method, payload ?: "{}".toRequestBody(JSON))
        }
        http.newCall(b.build()).execute().use { resp ->
            val text = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) {
                val msg = runCatching { gson.fromJson(text, ErrorBody::class.java)?.error }.getOrNull()
                error(msg ?: "The server answered ${resp.code}")
            }
            @Suppress("UNCHECKED_CAST")
            if (text.isBlank()) null as T else gson.fromJson<T>(text, type.type)
        }
    }

    /** The account's id and profile-picture version (0 = none). */
    suspend fun profile(baseUrl: String, deviceToken: String): Profile = withContext(Dispatchers.IO) {
        val req = Request.Builder().url("${baseUrl.trimEnd('/')}/api/auth/profile").header("Authorization", "Bearer $deviceToken").build()
        http.newCall(req).execute().use { resp ->
            if (!resp.isSuccessful) error("The server answered ${resp.code}")
            gson.fromJson(resp.body?.string().orEmpty(), Profile::class.java)
        }
    }

    /** Makes sure the camera backup folder is a Gallery library, then asks for a scan. */
    suspend fun ensureGalleryLibrary(baseUrl: String, deviceToken: String, name: String, path: String) {
        val libs = get(baseUrl, deviceToken, "/gallery/libraries", object : TypeToken<List<Library>>() {})
        val id = libs.firstOrNull { it.path == path }?.id
            ?: call(baseUrl, deviceToken, "POST", "/gallery/libraries", mapOf("name" to name, "path" to path), object : TypeToken<IdBody>() {}).id
        send(baseUrl, deviceToken, "POST", "/gallery/libraries/$id/scan", null)
    }

    private data class TokenResponse(val token: String, val expiresAt: Long)
    private data class ErrorBody(val error: String?)
    private data class IdBody(val id: Long)

    companion object {
        private val JSON = "application/json; charset=utf-8".toMediaType()
        fun q(s: String): String = URLEncoder.encode(s, "UTF-8")
    }
}

data class Profile(val id: Long, val username: String, val displayName: String?, val avatarVersion: Long)

data class Library(val id: Long, val name: String, val path: String)

// ---- Gallery ---------------------------------------------------------------

data class GItem(
    val id: Long,
    val name: String,
    val mediaType: String,
    val thumb: Long?,
    val takenAt: Long?,
    val width: Int?,
    val height: Int?,
    val duration: Double?,
    val place: String?,
    val favorite: Boolean,
)
data class GPage(val items: List<GItem>, val nextOffset: Long?)
data class GBucket(val year: Int, val month: Int, val count: Int)
data class GAlbum(val id: Long, val name: String, val count: Int, val coverItemId: Long?, val coverThumb: Long?, val ownerName: String, val role: String)

// ---- Music -----------------------------------------------------------------

data class MTrack(
    val id: Long,
    val name: String,
    val title: String,
    val artist: String,
    val album: String,
    val albumId: Long?,
    val artistId: Long?,
    val trackNo: Int?,
    val duration: Double?,
    val thumb: Long?,
    val trackGain: Double?,
    val albumGain: Double?,
    val size: Long?,
)
data class MAlbum(val id: Long, val name: String, val artist: String, val year: Int?, val trackCount: Int, val coverId: Long?, val coverThumb: Long?)
data class MArtist(val id: Long, val name: String, val albumCount: Int, val coverId: Long?, val coverThumb: Long?)
data class MPlaylist(val id: Long, val name: String, val smart: Boolean, val trackCount: Int)
data class MAlbumDetail(val album: MAlbum, val tracks: List<MTrack>)
data class MPlaylistDetail(val tracks: List<MTrack>)

// ---- Movies ----------------------------------------------------------------

data class VCard(
    val id: Long,
    val kind: String,
    val title: String,
    val year: Int?,
    val duration: Double?,
    val thumb: Long?,
    val hasBackdrop: Boolean,
    val position: Double,
    val completed: Boolean,
    val showId: Long?,
    val showTitle: String?,
    val season: Int?,
    val episode: Int?,
    val plot: String?,
)
data class VShow(val id: Long, val title: String, val year: Int?, val hasPoster: Boolean, val episodes: Int, val watched: Int)
data class VSeason(val season: Int, val episodes: List<VCard>)
data class VShowDetail(val seasons: List<VSeason>)
data class VHome(val continueWatching: List<VCard>, val nextUp: List<VCard>, val recentMovies: List<VCard>, val recentEpisodes: List<VCard>)
data class VIntro(val start: Double, val end: Double)
data class VSub(val key: String, val label: String, val bitmap: Boolean)
data class VDetails(
    val item: VCard,
    val plot: String?,
    val tagline: String?,
    val director: String?,
    val cast: List<String>,
    val playback: String,
    val next: VCard?,
    val intro: VIntro?,
    val creditsStart: Double?,
    val subtitles: List<VSub>,
    @SerializedName("hasBackdrop") val backdrop: Boolean,
)
data class VHls(val session: String, val playlist: String)
