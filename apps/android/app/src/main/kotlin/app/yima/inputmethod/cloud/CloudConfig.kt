package app.yima.inputmethod.cloud

import android.content.Context
import app.yima.inputmethod.settings.Settings
import java.net.URI
import org.json.JSONObject

/**
 * 云端大模型的配置（OpenAI 兼容接口，快捷翻译、释义兜底与云联想用）：地址与模型是明文设置，密钥在 [SecretStore]。
 * [toJson] 是交给 Rust 的那份（含解好的密钥），只在调 JNI 时临时拼，不留存。
 */
class CloudConfig(
    val baseUrl: String,
    val model: String,
    private val apiKey: String?,
    val translationAllowed: Boolean = false,
    val localServiceAllowed: Boolean = false,
) {
    /** 是否能使用配置的服务；Rust 侧再次校验环回范围和各项授权。 */
    val ready get() = baseUrl.isNotBlank() && model.isNotBlank() &&
        (!apiKey.isNullOrBlank() || (localServiceAllowed && isLoopback))

    private val isLoopback: Boolean
        get() = runCatching { URI(baseUrl).host?.lowercase() in setOf("localhost", "127.0.0.1", "[::1]", "::1") }
            .getOrDefault(false)

    /** 设置页显示用：只露末尾 4 位。 */
    val keyHint: String? get() = apiKey?.takeIf { it.length > 4 }?.let { "····${it.takeLast(4)}" }

    /** 发起翻译须有单独授权，并且是由翻译入口主动请求。 */
    fun toJson(predict: Boolean = false, translate: Boolean = false): String = JSONObject()
        .put("base_url", baseUrl)
        .put("model", model)
        .put("api_key", apiKey.orEmpty())
        .put("predict", predict)
        .put("translate", translate && translationAllowed)
        .put("local_service", localServiceAllowed)
        .toString()

    companion object {
        /** 与 PC 的 `PredictConfig` 缺省一致。 */
        const val DEFAULT_BASE_URL = "https://api.deepseek.com"
        const val DEFAULT_MODEL = "deepseek-flash"

        const val KEY_BASE_URL = "base_url"
        const val KEY_MODEL = "model"
        const val KEY_TRANSLATION = "allow_translation"
        const val KEY_LOCAL_SERVICE = "allow_local_service"

        fun load(context: Context): CloudConfig {
            val prefs = SecretStore.prefs(context)
            return CloudConfig(
                prefs.getString(KEY_BASE_URL, null) ?: DEFAULT_BASE_URL,
                prefs.getString(KEY_MODEL, null) ?: DEFAULT_MODEL,
                SecretStore.load(context),
                prefs.getBoolean(KEY_TRANSLATION, false),
                prefs.getBoolean(KEY_LOCAL_SERVICE, false),
            )
        }

        fun set(context: Context, key: String, value: String) {
            val prefs = SecretStore.prefs(context)
            val normalized = value.trim()
            val fallback = if (key == KEY_BASE_URL) DEFAULT_BASE_URL else DEFAULT_MODEL
            if (normalized == prefs.getString(key, fallback)) return
            context.getSharedPreferences("settings", Context.MODE_PRIVATE).edit()
                .putBoolean(Settings.KEY_CLOUD_PREDICT, false)
                .putBoolean(Settings.KEY_GLOSS_FILL, false)
                .apply()
            prefs.edit()
                .putString(key, normalized)
                .putBoolean(KEY_TRANSLATION, false)
                .putBoolean(KEY_LOCAL_SERVICE, false)
                .apply()
        }
    }
}
