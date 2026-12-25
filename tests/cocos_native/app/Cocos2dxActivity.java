package org.cocos2dx.lib;

import android.app.Activity;
import android.content.pm.ActivityInfo;
import android.content.pm.PackageManager;
import android.opengl.GLSurfaceView;
import android.os.Bundle;
import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.io.PrintStream;
import java.net.Socket;

/** Starts a game as the engine's own class of this name does. */
public class Cocos2dxActivity extends Activity {
    private GLSurfaceView view;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setShowWhenLocked(true);
        setTurnScreenOn(true);
        try {
            ActivityInfo info = getPackageManager().getActivityInfo(getComponentName(), PackageManager.GET_META_DATA);
            System.loadLibrary(info.metaData.getString("android.app.lib_name"));
        } catch (PackageManager.NameNotFoundException e) {
            throw new IllegalStateException(e);
        }
        view = new GLSurfaceView(this);
        view.setEGLContextClientVersion(2);
        view.setRenderer(new Cocos2dxRenderer());
        setContentView(view);
        new Thread(this::listen).start();
    }

    /** Passes on what the test on the PC wants to know, on the thread that draws. */
    private void listen() {
        try (Socket socket = new Socket("127.0.0.1", 18493)) {
            BufferedReader in = new BufferedReader(new InputStreamReader(socket.getInputStream()));
            PrintStream out = new PrintStream(socket.getOutputStream(), true);
            view.queueEvent(() -> out.println("ready"));
            for (String line; (line = in.readLine()) != null;) {
                String[] words = line.split(" ");
                long value = words.length > 1 ? Long.parseLong(words[1]) : 0;
                view.queueEvent(() -> out.println(Cocos2dxRenderer.nativeTest(words[0], value)));
            }
        } catch (java.io.IOException e) {
            android.util.Log.e("CocosTest", "The test is gone", e);
        }
        System.exit(0);
    }

    @Override
    protected void onResume() {
        super.onResume();
        view.onResume();
        view.queueEvent(Cocos2dxRenderer::nativeOnResume);
    }

    @Override
    protected void onPause() {
        super.onPause();
        view.onPause();
    }
}
