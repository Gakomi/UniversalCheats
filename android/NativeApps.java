package io.github.gakomi.universalcheats;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.*;
import android.content.pm.*;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;
import java.io.*;
import java.security.*;
import java.security.Signature;
import java.security.cert.Certificate;
import java.util.*;
import org.json.*;

/** Installed games: list, sign with a key that stays on this device, install, uninstall. */
final class NativeApps {
    private static final String ALIAS = "patched-apps";
    private static final String STORE = "AndroidKeyStore";
    // Android's answer to the last request. Older answers are ignored.
    private static int request;
    private static String status = "";
    private static Intent confirm;

    /** Called from the trainer's own threads. Answers start with "ok:" or "error:". */
    static String call(Activity activity, String action, String argument) {
        try {
            return "ok:" + run(activity, action, argument);
        } catch (Exception error) {
            android.util.Log.e("UniversalCheats", action, error);
            String message = error.getMessage();
            return "error:" + (message == null ? error.toString() : message);
        }
    }

    private static String run(Activity activity, String action, String argument) throws Exception {
        PackageManager pm = activity.getPackageManager();
        switch (action) {
            case "apps": return apps(activity).toString();
            case "cache": return activity.getCacheDir().getAbsolutePath();
            case "certificate": return encode(certificate().getEncoded());
            case "publicKey": return encode(certificate().getPublicKey().getEncoded());
            case "sign":
                Signature signature = Signature.getInstance("SHA256withECDSA");
                signature.initSign((PrivateKey) store().getKey(ALIAS, null));
                signature.update(Base64.decode(argument, 0));
                return encode(signature.sign());
            case "space": return Long.toString(activity.getCacheDir().getUsableSpace());
            case "allowed":
                if (pm.canRequestPackageInstalls()) return "1";
                activity.startActivity(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                        Uri.parse("package:" + activity.getPackageName())));
                return "0";
            case "verify": verify(pm, new JSONObject(argument)); return "";
            case "install": install(activity, new JSONObject(argument)); return "";
            case "uninstall":
                // Android deletes these with the app, and the new copy would not start without them.
                String[] extra = new File(android.os.Environment.getExternalStorageDirectory(),
                        "Android/obb/" + argument).list();
                if (extra != null && extra.length > 0)
                    throw new IOException("This game keeps extra data files (OBB) that uninstalling would delete. Nothing was changed.");
                pm.getPackageInstaller().uninstall(argument, answer(activity));
                return "";
            case "status": synchronized (NativeApps.class) { return status; }
            case "confirm":
                Intent intent;
                synchronized (NativeApps.class) {
                    intent = confirm;
                    confirm = null;
                    status = "";
                }
                if (intent != null) activity.startActivity(intent);
                return "";
            case "cancel":
                synchronized (NativeApps.class) { request++; }
                abandon(pm.getPackageInstaller());
                return "";
            default: throw new IllegalArgumentException(action);
        }
    }

    private static String encode(byte[] data) { return Base64.encodeToString(data, Base64.NO_WRAP); }

    private static KeyStore store() throws Exception {
        KeyStore store = KeyStore.getInstance(STORE);
        store.load(null);
        return store;
    }

    private static synchronized Certificate certificate() throws Exception {
        Certificate known = store().getCertificate(ALIAS);
        if (known != null) return known;
        Calendar end = Calendar.getInstance();
        end.add(Calendar.YEAR, 50);
        KeyPairGenerator generator = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, STORE);
        generator.initialize(new KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_SIGN)
                .setAlgorithmParameterSpec(new java.security.spec.ECGenParameterSpec("secp256r1"))
                .setDigests(KeyProperties.DIGEST_SHA256)
                .setCertificateSubject(new javax.security.auth.x500.X500Principal("CN=UniversalCheats patched copy"))
                .setCertificateNotAfter(end.getTime()).build());
        generator.generateKeyPair();
        return store().getCertificate(ALIAS);
    }

    /** Apps the user installed that have a launcher icon. */
    private static JSONArray apps(Activity activity) throws Exception {
        PackageManager pm = activity.getPackageManager();
        byte[] ours = certificate().getEncoded();
        Set<String> packages = new TreeSet<>();
        for (ResolveInfo info : pm.queryIntentActivities(
                new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER), 0))
            packages.add(info.activityInfo.packageName);
        packages.remove(activity.getPackageName());
        JSONArray result = new JSONArray();
        for (String name : packages) {
            try {
                PackageInfo info = pm.getPackageInfo(name, 0);
                ApplicationInfo app = info.applicationInfo;
                if ((app.flags & ApplicationInfo.FLAG_SYSTEM) != 0) continue;
                JSONArray apks = new JSONArray().put(app.sourceDir);
                if (app.splitSourceDirs != null) for (String split : app.splitSourceDirs) apks.put(split);
                result.put(new JSONObject().put("package", name)
                        .put("name", app.loadLabel(pm).toString())
                        .put("version", info.versionName == null ? "" : info.versionName)
                        .put("mine", pm.hasSigningCertificate(name, ours, PackageManager.CERT_INPUT_RAW_X509))
                        .put("apks", apks));
            } catch (PackageManager.NameNotFoundException removed) {
                // Uninstalled since the query.
            }
        }
        return result;
    }

    /** Ask Android to read an APK before anything is uninstalled for it. */
    private static void verify(PackageManager pm, JSONObject job) throws Exception {
        PackageInfo info = pm.getPackageArchiveInfo(job.getJSONArray("files").getString(0),
                PackageManager.GET_SIGNING_CERTIFICATES);
        if (info == null || info.signingInfo == null
                || !job.getString("package").equals(info.packageName))
            throw new IOException("Android cannot read the new APK. Nothing was changed.");
        if (!job.getBoolean("restore") && !Arrays.equals(
                info.signingInfo.getApkContentsSigners()[0].toByteArray(), certificate().getEncoded()))
            throw new IOException("The new APK has the wrong signature. Nothing was changed.");
        // Android refuses new installs of very old apps, even if one is installed now.
        int oldest = Build.VERSION.SDK_INT >= 35 ? 24 : Build.VERSION.SDK_INT >= 34 ? 23 : 0;
        if (info.applicationInfo.targetSdkVersion < oldest
                || info.applicationInfo.minSdkVersion > Build.VERSION.SDK_INT)
            throw new IOException("This Android version does not allow installing this app again. Nothing was changed.");
    }

    private static synchronized IntentSender answer(Context context) {
        status = "";
        confirm = null;
        Intent intent = new Intent(context, Receiver.class).putExtra("request", ++request);
        // Android adds its answer to this intent.
        return PendingIntent.getBroadcast(context, request, intent, PendingIntent.FLAG_UPDATE_CURRENT
                | (Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0)).getIntentSender();
    }

    private static void abandon(PackageInstaller installer) {
        for (PackageInstaller.SessionInfo old : installer.getMySessions()) {
            try {
                installer.abandonSession(old.getSessionId());
            } catch (RuntimeException finished) {
                // It ended in the meantime.
            }
        }
    }

    private static void install(Context context, JSONObject job) throws Exception {
        PackageInstaller installer = context.getPackageManager().getPackageInstaller();
        abandon(installer);
        JSONArray files = job.getJSONArray("files");
        long size = 0;
        for (int i = 0; i < files.length(); i++) size += new File(files.getString(i)).length();
        PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(
                PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        params.setAppPackageName(job.getString("package"));
        params.setInstallReason(PackageManager.INSTALL_REASON_USER);
        params.setSize(size);
        int id = installer.createSession(params);
        try (PackageInstaller.Session session = installer.openSession(id)) {
            for (int i = 0; i < files.length(); i++) {
                File file = new File(files.getString(i));
                try (InputStream in = new FileInputStream(file);
                        OutputStream out = session.openWrite(i + ".apk", 0, file.length())) {
                    byte[] buffer = new byte[1 << 18];
                    for (int n; (n = in.read(buffer)) > 0; ) out.write(buffer, 0, n);
                    session.fsync(out);
                }
            }
            session.commit(answer(context));
        } catch (Exception error) {
            abandon(installer);
            throw error;
        }
    }

    public static final class Receiver extends BroadcastReceiver {
        @Override public void onReceive(Context context, Intent intent) {
            synchronized (NativeApps.class) {
                if (intent.getIntExtra("request", 0) != request) return;
                int code = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
                if (code == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                    // Only a visible app may open the dialog, so the trainer asks for it.
                    confirm = intent.getParcelableExtra(Intent.EXTRA_INTENT);
                    status = "confirm";
                } else if (code == PackageInstaller.STATUS_SUCCESS) {
                    status = "done";
                } else if (code == PackageInstaller.STATUS_FAILURE_ABORTED) {
                    status = "Cancelled.";
                } else {
                    String message = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE);
                    status = "Android refused: " + (message == null ? "error " + code : message);
                }
            }
        }
    }

    private NativeApps() {}
}
