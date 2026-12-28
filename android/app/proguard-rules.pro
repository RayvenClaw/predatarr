# The serializers of our own classes are looked up by name.
-keepclassmembers class at.linuxio.predatarr.** {
    *** Companion;
    kotlinx.serialization.KSerializer serializer(...);
}
# stack traces of crashes stay readable; the source is open anyway
-keepattributes SourceFile,LineNumberTable
-dontobfuscate
