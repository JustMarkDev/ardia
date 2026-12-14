-keepattributes Signature,InnerClasses,EnclosingMethod,*Annotation*

-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.Library { *; }
-keep class * implements com.sun.jna.Callback { *; }
-keep class * extends com.sun.jna.Structure { *; }
-keep class * implements com.sun.jna.Structure$ByReference { *; }
-keep class * implements com.sun.jna.Structure$ByValue { *; }
-dontwarn java.awt.**

-keep class com.ardia.mobile.** { *; }
-keep class uniffi.** { *; }

-keepclassmembers class * {
    @android.webkit.JavascriptInterface <methods>;
}

-keepclasseswithmembernames,includedescriptorclasses class * {
    native <methods>;
}
-keep class com.ardia.talk.Phonon { *; }
-keep interface com.ardia.talk.Phonon$Sink { *; }
-keep class * implements com.ardia.talk.Phonon$Sink { *; }

-keep class * extends androidx.glance.appwidget.GlanceAppWidgetReceiver { <init>(); }
-keep class * extends androidx.glance.appwidget.GlanceAppWidget { <init>(); }
-keep class * extends androidx.glance.appwidget.action.ActionCallback { <init>(); }

-keep class * extends androidx.room.RoomDatabase { <init>(); }
-keep class * extends androidx.work.InputMerger { <init>(); }
-keep class * implements com.google.firebase.components.ComponentRegistrar { <init>(); }
