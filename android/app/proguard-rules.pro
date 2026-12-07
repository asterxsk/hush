-keep class com.asterxsk.hush.nativebridge.** { *; }
-keep interface com.asterxsk.hush.nativebridge.** { *; }
-keep class * implements com.asterxsk.hush.nativebridge.DownloadProgressListener {
    public void onProgress(long, long, long, java.lang.String);
}
