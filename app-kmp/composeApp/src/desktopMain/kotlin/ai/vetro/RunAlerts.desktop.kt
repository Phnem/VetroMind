package ai.vetro

import ai.vetro.model.AgentRun
import androidx.compose.runtime.Composable

@Composable internal actual fun RunAlertButton(run: AgentRun, endpoint: String, en: Boolean, notify: (String) -> Unit) = Unit
internal actual fun stopRunAlerts() = Unit
