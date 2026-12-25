package org.cocos2dx.lib;

import android.opengl.GLES20;
import android.opengl.GLSurfaceView;
import javax.microedition.khronos.egl.EGLConfig;
import javax.microedition.khronos.opengles.GL10;

class Cocos2dxRenderer implements GLSurfaceView.Renderer {
    static native void nativeRender();
    static native void nativeOnResume();
    static native String nativeTest(String command, long value);

    @Override
    public void onSurfaceCreated(GL10 gl, EGLConfig config) {}

    @Override
    public void onSurfaceChanged(GL10 gl, int width, int height) {}

    @Override
    public void onDrawFrame(GL10 gl) {
        GLES20.glClearColor(0.1f, 0.2f, 0.4f, 1);
        GLES20.glClear(GLES20.GL_COLOR_BUFFER_BIT);
        nativeRender();
    }
}
