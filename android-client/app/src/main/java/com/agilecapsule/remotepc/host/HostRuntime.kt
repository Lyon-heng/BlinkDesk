package com.agilecapsule.remotepc.host

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** 被控端运行阶段。 */
enum class HostPhase {
    STOPPED,
    STARTING,
    WAITING,
    CONNECTED,
    ERROR
}

data class HostStatus(
    val running: Boolean = false,
    val phase: HostPhase = HostPhase.STOPPED,
    val clientName: String = "",
    val detail: String = "",
    val localWsUrl: String = ""
)

/** 被控端状态的进程内单例，Compose 直接 collect 它。 */
object HostRuntime {
    private val _status = MutableStateFlow(HostStatus())
    val status: StateFlow<HostStatus> = _status.asStateFlow()

    fun update(newStatus: HostStatus) {
        _status.value = newStatus
    }

    fun update(transform: (HostStatus) -> HostStatus) {
        _status.value = transform(_status.value)
    }
}
