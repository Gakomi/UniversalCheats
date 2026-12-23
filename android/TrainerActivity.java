package io.github.gakomi.universalcheats;

import android.app.NativeActivity;
import android.content.Intent;
import android.net.Uri;
import android.os.*;
import android.provider.Settings;
import java.io.File;

public final class TrainerActivity extends NativeActivity {
    private static final String GN = "app.gamenative";
    private static final String CMOD = "com.winlator.cmod";

    // Called from android_main, on the native rendering thread.
    public int dispatch(String action, String pkg, String target) {
        Intent service = new Intent(this, BridgeService.class);
        try {
            switch (action) {
                case "files":
                    if (Environment.isExternalStorageManager()) return 1;
                    try {
                        startActivity(new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                                Uri.parse("package:" + getPackageName())));
                    } catch (android.content.ActivityNotFoundException e) {
                        startActivity(new Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION));
                    }
                    return 0;
                case "notifications":
                    if (Build.VERSION.SDK_INT >= 33 &&
                            checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) != 0 &&
                            !getPreferences(0).getBoolean("asked", false)) {
                        getPreferences(0).edit().putBoolean("asked", true).apply();
                        runOnUiThread(() -> requestPermissions(
                                new String[]{android.Manifest.permission.POST_NOTIFICATIONS}, 1));
                        return 0;
                    }
                    return 1;
                case "stop":
                    stopService(service);
                    return 1;
            }
            Intent intent = getPackageManager().getLaunchIntentForPackage(pkg);
            if (action.equals("installed")) return intent == null ? 0 : 1;
            if (action.equals("open")) {
                if (intent == null) {
                    String site = GN.equals(pkg) ? "https://gamenative.app/" :
                            CMOD.equals(pkg) ? "https://github.com/coffincolors/winlator/releases" :
                            "https://github.com/brunodev85/winlator/releases";
                    intent = new Intent(Intent.ACTION_VIEW, Uri.parse(site));
                }
                startActivity(intent);
                return 1;
            }
            if (!action.equals("launch") || intent == null) return -1;
            boolean direct = !target.isEmpty();
            if (direct && GN.equals(pkg)) {
                Uri uri = Uri.parse("gamenative://run").buildUpon()
                        .appendQueryParameter("appid", target).build();
                intent = new Intent(Intent.ACTION_VIEW, uri).setPackage(pkg);
            } else if (direct && CMOD.equals(pkg)) {
                String[] parts = target.split(":", 2);
                int id = Integer.parseInt(parts[0]);
                if (id <= 0 || parts.length != 2 || !parts[1].startsWith("/") ||
                        !parts[1].endsWith(".desktop")) return -1;
                intent = new Intent().setClassName(pkg, pkg + ".XServerDisplayActivity")
                        .putExtra("container_id", id).putExtra("shortcut_path", parts[1])
                        .putExtra("shortcut_name", new File(parts[1]).getName().replaceFirst("\\.desktop$", ""));
            } else {
                direct = false;
            }
            if (startForegroundService(service) == null) return -1;
            startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            return direct ? 1 : 0;
        } catch (RuntimeException error) {
            android.util.Log.e("UniversalCheats", action, error);
            if (action.equals("launch")) stopService(service);
            return -1;
        }
    }

    @Override protected void onDestroy() {
        stopService(new Intent(this, BridgeService.class));
        super.onDestroy();
    }
}
