
-keep class com.follow.clash.models.** { *; }

-keep class com.follow.clash.service.models.** { *; }

# ML Kit names its component registrars in the manifest and builds each one by reflection;
# without their no-argument constructors the barcode component is never registered.
-keep class * implements com.google.firebase.components.ComponentRegistrar { <init>(); }
