-keepattributes *Annotation*,InnerClasses,Signature,Exceptions
-keep class org.webrtc.** { *; }
-keep class * implements org.webrtc.RendererCommon$RendererEvents { *; }
-keep class * implements org.webrtc.VideoDecoderFactory { *; }
-keep class * implements org.webrtc.VideoEncoderFactory { *; }
-keep class * implements org.webrtc.VideoSink { *; }

-keep class com.agilecapsule.remotepc.signaling.** { *; }
-keep class com.agilecapsule.remotepc.protocol.** { *; }
-keep class com.agilecapsule.remotepc.contract.** { *; }
-keep class com.agilecapsule.remotepc.storage.** { *; }
-keep class com.agilecapsule.remotepc.input.** { *; }
-keep class com.agilecapsule.remotepc.tailscale.** { *; }

# Keep kotlinx.serialization generated serializers & Companions across R8 release minification
-keepclassmembers class com.agilecapsule.remotepc.** {
    *** Companion;
}
-keep,includedescriptorclasses class com.agilecapsule.remotepc.**$$serializer { *; }
-keepclasseswithmembers class com.agilecapsule.remotepc.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keep class tsbridge.** { *; }
-keep class go.** { *; }

# WireGuard tunnel 库（GoBackend / VpnService / native 绑定 / AIDL 生成类）
-keep class com.wireguard.** { *; }
-keep class com.agilecapsule.remotepc.wg.** { *; }

# 手机被控端（HostService / 无障碍服务 / WebRTC 编码工厂 / 信令）
-keep class com.agilecapsule.remotepc.host.** { *; }

# NectarLink core（UniFFI + JNA 绑定）
# JNA 在运行时反射查找 Structure 字段、Callback 方法与 Library 接口，
# 同时 libjnidispatch 会反射 JNA 内部与 java.nio.Buffer 的字段。
-keepattributes *Annotation*,Signature,InnerClasses,EnclosingMethod,SourceFile,LineNumberTable
-keep class com.sun.jna.** { *; }
-keep interface com.sun.jna.** { *; }
-keep class * extends com.sun.jna.Structure {
    public <init>(...);
    <fields>;
    <methods>;
}
-keep class * implements com.sun.jna.Structure$ByValue { *; }
-keep class * implements com.sun.jna.Structure$ByReference { *; }
-keep class * implements com.sun.jna.Callback { *; }
-keep class * implements com.sun.jna.Library { *; }
-keepclassmembers class java.nio.Buffer {
    long address;
    int capacity;
}
-dontwarn com.sun.jna.**
-dontwarn java.awt.**
-keep class app.nectarlink.core.** { *; }
-keep interface app.nectarlink.core.** { *; }

# 保留所有 JNI 原生方法及声明类，避免被混淆裁剪导致 native 绑定失败
-keepclasseswithmembernames class * {
    native <methods>;
}

# 二维码扫码：CameraX 与 ML Kit 离线条码识别（含模型加载/工厂反射）
-keep class androidx.camera.** { *; }
-keep class com.google.mlkit.** { *; }
-keep class com.google.android.gms.vision.** { *; }
-keep class com.google.mlkit.samples.** { *; }
