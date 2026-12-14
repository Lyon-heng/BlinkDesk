package com.agilecapsule.remotepc.host

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.AccessibilityService.GestureResultCallback
import android.accessibilityservice.GestureDescription
import android.content.ComponentName
import android.content.Context
import android.provider.Settings
import android.view.accessibility.AccessibilityEvent

/**
 * 被控端无障碍服务：唯一能免 ADB 完成「点按 / 滑动 / 返回 / 主页 / 文本输入」的入口。
 *
 * manifest 中已声明 BIND_ACCESSIBILITY_SERVICE，并通过 res/xml/accessibility_service_config.xml
 * 打开 canPerformGestures；用户未授权时本服务 instance 为 null，InputInjector 会静默忽略所有注入。
 */
class HostAccessibilityService : AccessibilityService() {

    override fun onServiceConnected() {
        super.onServiceConnected()
        instance = this
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        // 不消费事件；只在用户主动注入时使用无障碍能力。
    }

    override fun onInterrupt() {}

    override fun onDestroy() {
        if (instance === this) instance = null
        super.onDestroy()
    }

    fun dispatchGestureSafe(
        gesture: GestureDescription,
        callback: GestureResultCallback? = null
    ): Boolean = runCatching {
        dispatchGesture(gesture, callback, null)
    }.getOrDefault(false)

    fun performGlobalActionSafe(action: Int) {
        runCatching { performGlobalAction(action) }
    }

    companion object {
        @Volatile
        var instance: HostAccessibilityService? = null

        /** 读取「设置 → 无障碍」里是否已勾选本服务。 */
        fun isEnabled(context: Context): Boolean {
            val expected = ComponentName(context, HostAccessibilityService::class.java)
            val enabled = runCatching {
                Settings.Secure.getString(
                    context.contentResolver,
                    Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES
                )
            }.getOrNull().orEmpty()
            if (enabled.isBlank()) return false
            val full = expected.flattenToString()
            val short = expected.flattenToShortString()
            return enabled.split(':').any { entry ->
                entry.equals(full, ignoreCase = true) || entry.equals(short, ignoreCase = true)
            }
        }
    }
}
