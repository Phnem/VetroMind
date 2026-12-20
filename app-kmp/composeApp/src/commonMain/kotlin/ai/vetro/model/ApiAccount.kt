package ai.vetro.model

import kotlinx.serialization.Serializable

internal val apiProviders = linkedMapOf(
    "openrouter" to "OpenRouter", "openai" to "OpenAI", "gemini" to "Google Gemini",
    "anthropic" to "Anthropic · Claude", "deepseek" to "DeepSeek", "groq" to "Groq",
    "xai" to "xAI", "mistral" to "Mistral",
)

// Shared prefixes such as sk- require an explicit choice. Never probe unrelated APIs.
private val keyPrefixes = mapOf(
    "sk-or-" to "openrouter", "sk-ant-" to "anthropic", "sk-proj-" to "openai",
    "sk-svcacct-" to "openai", "AIza" to "gemini", "AQ." to "gemini",
    "gsk_" to "groq", "xai-" to "xai",
).entries.sortedByDescending { it.key.length }

internal fun detectProvider(key: String): String? =
    keyPrefixes.firstOrNull { key.trim().startsWith(it.key) }?.value

@Serializable
data class ApiModel(val id: String, val name: String, val context: Int = 0)

@Serializable
data class ApiAccount(
    val id: String,
    val provider: String,
    val active: Boolean,
    val models: List<ApiModel>,
    val selected: List<String>,
) {
    val title get() = (apiProviders[provider] ?: provider) + " · " + id.take(5).uppercase()
    fun route(model: String) = "api:$id:$model"
}

internal fun List<ApiAccount>.chatModels() = filter { it.active }.flatMap { account ->
    account.selected.mapNotNull { id ->
        account.models.find { it.id == id }?.let { account to it }
    }
}

internal fun List<ApiAccount>.chatModel(route: String?) =
    if (route?.startsWith("api:") != true) null
    else chatModels().find { (account, model) -> account.route(model.id) == route }
