package io.github.gakomi.universalcheats;

import android.app.NativeActivity;
import android.content.Intent;
import android.net.Uri;
import android.os.*;
import android.provider.Settings;
import android.view.WindowInsets;
import android.content.ClipData;
import androidx.core.content.FileProvider;
import java.io.File;

public final class TrainerActivity extends NativeActivity {
    private static final String GN = "app.gamenative";
    private static final String CMOD = "com.winlator.cmod";
    private static final String WIN = "com.winlator";
    private volatile int topInset;
    private Uri runner;
    /** The running Android game, to go back to. Null for games in a runtime. */
    private String game;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        android.view.View decor = getWindow().getDecorView();
        decor.setOnApplyWindowInsetsListener((view, insets) -> {
            topInset = insets.getInsetsIgnoringVisibility(
                    WindowInsets.Type.statusBars() | WindowInsets.Type.displayCutout()).top;
            return view.onApplyWindowInsets(insets);
        });
        decor.requestApplyInsets();
    }

    @Override protected void onResume() {
        super.onResume();
        OverlayBubbleService.trainerVisible(true);
    }

    @Override protected void onPause() {
        super.onPause();
        // In split screen the trainer stays visible beside the game.
        if (!isInMultiWindowMode()) leave();
    }

    @Override protected void onStop() {
        super.onStop();
        leave();
    }

    private void leave() {
        OverlayBubbleService.trainerVisible(false);
        OverlayBubbleService.start(this);
    }

    /** Leaves the trainer for the game. */
    private void minimize() {
        if (OverlayBubbleService.collapse()) return;
        Intent open = game == null ? null : getPackageManager().getLaunchIntentForPackage(game);
        if (open == null) moveTaskToBack(true);
        else startActivity(open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
    }

    private boolean runtimeSigner(String pkg, byte[] certificate) {
        try {
            byte[] hash = java.security.MessageDigest.getInstance("SHA-256").digest(certificate);
            String hex = String.format(java.util.Locale.ROOT, "%064x", new java.math.BigInteger(1, hash));
            switch (pkg) {
                case GN:
                    // GameNative rotates its signer on Android 13+.
                    return hex.equals("84f18931feba0334b66e5d1fc94a3f396a77f2b384c4a5da90ec76c59cb629de")
                        || hex.equals("3f746fa67737b2dc30cbc99c6ab67560e28bd17d21265e820610d61edf4671c6");
                case CMOD: return hex.equals("596b4d3f71dadbb13eb1a79d70fe96dd1283de414ac4aa6e9d7a4b619378daac");
                case WIN: return hex.equals("e576bf5035e4bba4efb2c5099f9d74a95cc3abe8e3b6b0c72219cc07eac8c8fb");
                default: return false;
            }
        } catch (java.security.NoSuchAlgorithmException e) {
            return false;
        }
    }

    public String nativeApps(String action, String argument) {
        return NativeApps.call(this, action, argument);
    }

    private int installPackage(String pkg) {
        boolean update = getPackageName().equals(pkg);
        if (!update && !GN.equals(pkg) && !CMOD.equals(pkg) && !WIN.equals(pkg)) return -1;
        File apk = new File(getCacheDir(), update ? "updates/universal_cheats-update.apk" : "runtimes/" + pkg + ".apk");
        android.content.pm.PackageManager pm = getPackageManager();
        android.content.pm.PackageInfo info = pm.getPackageArchiveInfo(apk.getPath(),
                android.content.pm.PackageManager.GET_SIGNING_CERTIFICATES);
        if (info == null || !pkg.equals(info.packageName) || info.signingInfo == null
                || info.signingInfo.getApkContentsSigners().length == 0)
            return -1;
        for (android.content.pm.Signature signer : info.signingInfo.getApkContentsSigners()) {
            if (update ? !pm.hasSigningCertificate(pkg, signer.toByteArray(),
                    android.content.pm.PackageManager.CERT_INPUT_RAW_X509)
                    : !runtimeSigner(pkg, signer.toByteArray())) return -1;
        }
        if (!pm.canRequestPackageInstalls()) {
            runOnUiThread(() -> {
                try {
                    startActivityForResult(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                            Uri.parse("package:" + getPackageName())),
                            update ? 42 : GN.equals(pkg) ? 43 : CMOD.equals(pkg) ? 44 : 45);
                } catch (RuntimeException error) {
                    android.widget.Toast.makeText(this, "Enable Install unknown apps in Settings",
                            android.widget.Toast.LENGTH_LONG).show();
                }
            });
            return 0;
        }
        Uri uri = FileProvider.getUriForFile(this, getPackageName() + ".updates", apk);
        startActivity(new Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, "application/vnd.android.package-archive")
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK));
        return 1;
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request >= 42 && request <= 45 && getPackageManager().canRequestPackageInstalls())
            dispatch(request == 42 ? "update" : "installRuntime",
                    request == 43 ? GN : request == 44 ? CMOD : WIN, "");
    }

    // Called from the native threads that draw the trainer.
    public int dispatch(String action, String pkg, String target) {
        Intent service = new Intent(this, BridgeService.class);
        try {
            switch (action) {
                case "statusBarHeight":
                    int idBar = getResources().getIdentifier("status_bar_height", "dimen", "android");
                    return Math.max(topInset, idBar == 0 ? 0 : getResources().getDimensionPixelSize(idBar));
                case "keyboardHeight":
                    WindowInsets insets = getWindow().getDecorView().getRootWindowInsets();
                    return insets == null ? 0 : insets.getInsets(WindowInsets.Type.ime()).bottom;
                case "update":
                    return installPackage(getPackageName());
                case "installRuntime":
                    return installPackage(pkg);
                case "runner":
                    runner = null;
                    if (target.isEmpty()) return 0;
                    if (!target.equals(new File(target).getName())
                            || !(target.endsWith(".wcp") || target.endsWith(".wcp.xz"))) return -1;
                    File file = new File(Environment.getExternalStoragePublicDirectory(
                            Environment.DIRECTORY_DOWNLOADS), target);
                    if (!file.isFile()) return -1;
                    runner = FileProvider.getUriForFile(this, getPackageName() + ".updates", file);
                    return 1;
                case "files":
                    if (Environment.isExternalStorageManager()) return 1;
                    try {
                        startActivity(new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                                Uri.parse("package:" + getPackageName())));
                    } catch (android.content.ActivityNotFoundException e) {
                        startActivity(new Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION));
                    }
                    return 0;
                case "hasFiles":
                    return Environment.isExternalStorageManager() ? 1 : 0;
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
                    OverlayBubbleService.stop(this);
                    return 1;
                case "overlayAllowed":
                    return OverlayBubbleService.allowed(this) ? 1 : 0;
                case "overlaySettings":
                    try {
                        startActivity(new Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                                Uri.parse("package:" + getPackageName())));
                    } catch (android.content.ActivityNotFoundException e) {
                        startActivity(new Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION));
                    }
                    return 1;
                case "appSettings":
                    startActivity(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                            Uri.parse("package:" + getPackageName())));
                    return 1;
                case "minimize":
                    runOnUiThread(this::minimize);
                    return 1;
                case "typing":
                    OverlayBubbleService.typing(!target.isEmpty());
                    return 1;
            }
            Intent intent = getPackageManager().getLaunchIntentForPackage(pkg);
            if (action.equals("installed")) return intent == null ? 0 : 1;
            if (action.equals("open")) {
                if (intent == null) return -1;
                if (runner != null) {
                    Intent view = new Intent(Intent.ACTION_VIEW).setPackage(pkg)
                            .setDataAndType(runner, "application/octet-stream")
                            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                    if (view.resolveActivity(getPackageManager()) != null) intent = view;
                    intent.setClipData(ClipData.newRawUri("Proton package", runner));
                    intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                    runner = null;
                }
                startActivity(intent);
                return 1;
            }
            if (action.equals("launchBeside") && intent != null) {
                intent.addFlags(Intent.FLAG_ACTIVITY_LAUNCH_ADJACENT);
                action = "launch";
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
            if (runner != null) {
                intent.setClipData(ClipData.newRawUri("Proton package", runner));
                intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                runner = null;
            }
            if (startForegroundService(service) == null) return -1;
            startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            game = GN.equals(pkg) || CMOD.equals(pkg) || WIN.equals(pkg) ? null : pkg;
            return direct ? 1 : 0;
        } catch (RuntimeException error) {
            android.util.Log.e("UniversalCheats", action, error);
            if (action.equals("launch")) stopService(service);
            return -1;
        }
    }

    @Override protected void onDestroy() {
        // winit does not end its thread, and NativeActivity would wait for it
        // forever. The services and the bubble would then stay as well.
        OverlayBubbleService.finish();
        stopService(new Intent(this, BridgeService.class));
        OverlayBubbleService.stop(this);
        android.os.Process.killProcess(android.os.Process.myPid());
        super.onDestroy();
    }
}
