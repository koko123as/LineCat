
-keep class com.season.cat.models.** { *; }

-keep class com.season.cat.service.models.** { *; }

# Gson serializes the observation and its run identity by field name.
-keep class com.season.cat.ServiceStateMachine$Observation { *; }
-keep class com.season.cat.common.RunId { *; }
