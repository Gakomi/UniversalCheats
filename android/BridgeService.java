package io.github.gakomi.universalcheats;

import android.app.*;
import android.content.Intent;
import android.os.*;

public final class BridgeService extends Service {
    private PowerManager.WakeLock lock;

    @Override public void onCreate() {
        super.onCreate();
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(
                "bridge", "Game bridge", NotificationManager.IMPORTANCE_LOW));
        PendingIntent open = PendingIntent.getActivity(this, 0,
                new Intent(this, TrainerActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                PendingIntent.FLAG_IMMUTABLE);
        Notification notification = new Notification.Builder(this, "bridge")
                .setSmallIcon(android.R.drawable.ic_media_play)
                .setContentTitle("UniversalCheats bridge active")
                .setContentText("Return to the trainer to disconnect")
                .setContentIntent(open).setOngoing(true)
                .addAction(new Notification.Action.Builder(null, "Open Cheats Overlay", open).build())
                .build();
        startForeground(18492, notification);
        lock = getSystemService(PowerManager.class).newWakeLock(
                PowerManager.PARTIAL_WAKE_LOCK, "UniversalCheats:bridge");
        lock.acquire();
    }

    @Override public int onStartCommand(Intent intent, int flags, int id) {
        return START_NOT_STICKY;
    }

    @Override public IBinder onBind(Intent intent) { return null; }

    @Override public void onDestroy() {
        if (lock != null && lock.isHeld()) lock.release();
        stopForeground(STOP_FOREGROUND_REMOVE);
        OverlayBubbleService.stop(this);
        super.onDestroy();
    }
}
