# ProGuard / R8 rules for Garnet FAS Manager with kotlinx.serialization
-keepattributes *Annotation*, InnerClasses
-dontnote kotlinx.serialization.AnnotationsKt
-keepclassmembers class kotlinx.serialization.json.** { *** Companion; }
-keepclasseswithmembers class kotlinx.serialization.json.** { kotlinx.serialization.KSerializer serializer(...); }
-keep,includedescriptorclasses class com.garnet.fas.manager.data.**$$serializer { *; }
-keepclassmembers class com.garnet.fas.manager.data.** { *** Companion; }
-keepclasseswithmembers class com.garnet.fas.manager.data.** { kotlinx.serialization.KSerializer serializer(...); }
