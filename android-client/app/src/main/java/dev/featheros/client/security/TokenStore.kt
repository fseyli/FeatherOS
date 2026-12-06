package dev.featheros.client.security

import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

data class ServerProfile(
    val serverName: String,
    val lanUrl: String?,
    val vpnUrl: String?,
    val deviceId: String,
    val deviceName: String,
    val tokenPrefix: String?,
    val autoCameraBackup: Boolean,
    val lastCameraSyncEpoch: Long,
    val lastCameraCount: Int,
)

/**
 * Hardware-backed Android Keystore (AES-256-GCM) storage for Feather OS
 * revocable `fth_...` device tokens and connection preferences.
 */
class TokenStore(context: Context) {
    private val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    fun saveToken(rawToken: String) {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, getOrCreateSecretKey())
        val iv = cipher.iv
        val ciphertext = cipher.doFinal(rawToken.toByteArray(Charsets.UTF_8))
        val combined = ByteArray(iv.size + ciphertext.size)
        System.arraycopy(iv, 0, combined, 0, iv.size)
        System.arraycopy(ciphertext, 0, combined, iv.size, ciphertext.size)
        prefs.edit().putString(KEY_ENC_TOKEN, Base64.encodeToString(combined, Base64.NO_WRAP)).apply()
    }

    fun loadToken(): String? {
        val encoded = prefs.getString(KEY_ENC_TOKEN, null) ?: return null
        return runCatching {
            val combined = Base64.decode(encoded, Base64.NO_WRAP)
            if (combined.size <= GCM_IV_LEN) return null
            val iv = combined.copyOfRange(0, GCM_IV_LEN)
            val ciphertext = combined.copyOfRange(GCM_IV_LEN, combined.size)
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, getOrCreateSecretKey(), GCMParameterSpec(128, iv))
            String(cipher.doFinal(ciphertext), Charsets.UTF_8)
        }.getOrNull()
    }

    fun clearToken() {
        prefs.edit()
            .remove(KEY_ENC_TOKEN)
            .remove(KEY_TOKEN_PREFIX)
            .apply()
    }

    fun isPaired(): Boolean = loadToken() != null && (!getProfile().lanUrl.isNullOrBlank() || !getProfile().vpnUrl.isNullOrBlank())

    fun savePairing(
        serverName: String,
        lanUrl: String?,
        vpnUrl: String?,
        deviceName: String,
        token: String,
        tokenPrefix: String,
    ) {
        saveToken(token)
        val safeId = sanitizeDeviceId(deviceName)
        prefs.edit()
            .putString(KEY_SERVER_NAME, serverName.ifBlank { "Feather OS" })
            .putString(KEY_LAN_URL, lanUrl?.trim()?.ifBlank { null })
            .putString(KEY_VPN_URL, vpnUrl?.trim()?.ifBlank { null })
            .putString(KEY_DEVICE_NAME, deviceName)
            .putString(KEY_DEVICE_ID, safeId)
            .putString(KEY_TOKEN_PREFIX, tokenPrefix)
            .apply()
    }

    fun updateLanUrl(lanUrl: String?) {
        prefs.edit().putString(KEY_LAN_URL, lanUrl?.trim()?.ifBlank { null }).apply()
    }

    fun updateVpnUrl(vpnUrl: String?) {
        prefs.edit().putString(KEY_VPN_URL, vpnUrl?.trim()?.ifBlank { null }).apply()
    }

    fun updateServerName(name: String) {
        if (name.isNotBlank()) prefs.edit().putString(KEY_SERVER_NAME, name).apply()
    }

    fun setAutoCameraBackup(enabled: Boolean) {
        prefs.edit().putBoolean(KEY_AUTO_BACKUP, enabled).apply()
    }

    fun recordCameraSync(epochSec: Long, count: Int) {
        prefs.edit()
            .putLong(KEY_LAST_SYNC_EPOCH, epochSec)
            .putInt(KEY_LAST_SYNC_COUNT, count)
            .apply()
    }

    /** Photo-backup and app preferences (simple on/off flags). */
    fun getFlag(key: String, default: Boolean): Boolean = prefs.getBoolean("flag_$key", default)

    fun getText(key: String): String? = prefs.getString("text_$key", null)

    fun setText(key: String, value: String?) {
        prefs.edit().putString("text_$key", value).apply()
    }

    fun setFlag(key: String, value: Boolean) {
        prefs.edit().putBoolean("flag_$key", value).apply()
    }

    fun getProfile(): ServerProfile {
        val defaultName = "${Build.MANUFACTURER} ${Build.MODEL}".trim().ifBlank { "Android-Device" }
        val devName = prefs.getString(KEY_DEVICE_NAME, defaultName) ?: defaultName
        return ServerProfile(
            serverName = prefs.getString(KEY_SERVER_NAME, "Feather OS") ?: "Feather OS",
            lanUrl = prefs.getString(KEY_LAN_URL, null),
            vpnUrl = prefs.getString(KEY_VPN_URL, null),
            deviceId = prefs.getString(KEY_DEVICE_ID, sanitizeDeviceId(devName)) ?: sanitizeDeviceId(devName),
            deviceName = devName,
            tokenPrefix = prefs.getString(KEY_TOKEN_PREFIX, null),
            autoCameraBackup = prefs.getBoolean(KEY_AUTO_BACKUP, false),
            lastCameraSyncEpoch = prefs.getLong(KEY_LAST_SYNC_EPOCH, 0L),
            lastCameraCount = prefs.getInt(KEY_LAST_SYNC_COUNT, 0),
        )
    }

    private fun getOrCreateSecretKey(): SecretKey {
        val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        (ks.getKey(KEY_ALIAS, null) as? SecretKey)?.let { return it }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        val spec = KeyGenParameterSpec.Builder(
            KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        gen.init(spec)
        return gen.generateKey()
    }

    companion object {
        private const val ANDROID_KEYSTORE = "AndroidKeyStore"
        private const val KEY_ALIAS = "feather_device_token_aes256"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private const val GCM_IV_LEN = 12

        private const val PREFS_NAME = "feather_companion_prefs"
        private const val KEY_ENC_TOKEN = "enc_device_token"
        private const val KEY_SERVER_NAME = "server_name"
        private const val KEY_LAN_URL = "lan_url"
        private const val KEY_VPN_URL = "vpn_url"
        private const val KEY_DEVICE_ID = "device_id"
        private const val KEY_DEVICE_NAME = "device_name"
        private const val KEY_TOKEN_PREFIX = "token_prefix"
        private const val KEY_AUTO_BACKUP = "auto_camera_backup"
        private const val KEY_LAST_SYNC_EPOCH = "last_camera_sync_epoch"
        private const val KEY_LAST_SYNC_COUNT = "last_camera_sync_count"

        fun sanitizeDeviceId(raw: String): String {
            val cleaned = raw.lowercase()
                .map { if (it.isLetterOrDigit() || it == '-' || it == '_') it else '-' }
                .joinToString("")
                .trim('-')
                .take(48)
            return cleaned.ifBlank { "android-device" }
        }
    }
}
