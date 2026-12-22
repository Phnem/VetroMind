package ai.vetro

import ai.vetro.model.AgentRun
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import kotlinx.serialization.Serializable

@Serializable internal data class CompletedMedia(val id: String, val kind: String)
@Serializable internal data class RunProgress(
    val status: String, val chat: String, val steps: List<Int>, val media: List<CompletedMedia>,
    val saved: Boolean = false, val branch: String? = null,
) {
    val terminal get() = status in setOf("done", "error", "cancelled")
}

internal data class AlertTarget(val chat: String, val branch: String?, val saved: Boolean)
internal val notificationTarget = mutableStateOf<AlertTarget?>(null)

@Composable internal expect fun RunAlertButton(run: AgentRun, endpoint: String, en: Boolean, notify: (String) -> Unit)
internal expect fun stopRunAlerts()
