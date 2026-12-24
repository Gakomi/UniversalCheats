package io.github.gakomi.universalcheats;

import android.animation.ValueAnimator;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.res.Configuration;
import android.graphics.*;
import android.graphics.drawable.AdaptiveIconDrawable;
import android.graphics.drawable.Drawable;
import android.hardware.display.DisplayManager;
import android.os.*;
import android.provider.Settings;
import android.text.InputType;
import android.view.*;
import android.view.inputmethod.*;

/**
 * The bubble above a running game, and the panel with the trainer that it opens.
 * The game stays the active app, so it keeps running. The panel is drawn by
 * src/android/bubble.rs. Everything here runs on the main thread.
 */
public final class OverlayBubbleService extends Service {
    // The same library that NativeActivity has loaded, with the same variables.
    static { System.loadLibrary("universal_cheats"); }

    private static final int BUSY = -1, GONE = 0, LIVE = 2;
    private static final int START = 0, END = 1, MOVE = 2, CANCEL = 3;
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static OverlayBubbleService running;
    /** Nothing is shown above the trainer's own window. */
    private static boolean trainerVisible;

    /** Without a game, or if the user wants no bubble, it is GONE. BUSY means to ask again. */
    private static native int status();
    /** Returns once the old surface is no longer used. */
    private static native void surface(Surface surface, int width, int height, float density);
    private static native void touch(int action, int finger, float x, float y);
    private static native void type(String text, int erase);
    private static native void key(int code);
    /** The part of the panel that the keyboard covers, in pixels. */
    private static native void keyboard(int height);
    /** The user has finished typing. */
    private static native void blur();
    /** Frees everything that was kept to open the panel again. */
    private static native void end();
    /** Saves everything and lets go of the game, before the process ends. */
    static native void finish();

    private WindowManager windows;
    private Context context;
    private float density;
    private Bubble bubble;
    private Panel panel;
    /** Where the bubble rests: its side, and its height as a part of the screen. */
    private boolean right = true;
    private float height = .25f;

    static boolean allowed(Context context) { return Settings.canDrawOverlays(context); }

    static void start(Context context) {
        if (status() != GONE && allowed(context))
            context.startService(new Intent(context, OverlayBubbleService.class));
    }

    static void stop(Context context) {
        context.stopService(new Intent(context, OverlayBubbleService.class));
    }

    static void trainerVisible(boolean visible) {
        trainerVisible = visible;
        if (running != null) running.update();
    }

    /** Closes the panel. False if there is none. */
    static boolean collapse() {
        if (running == null || running.panel == null) return false;
        running.close();
        return true;
    }

    /** Called by the panel's own thread when a text field gets or loses the focus. */
    static void typing(boolean on) {
        MAIN.post(() -> {
            if (running != null && running.panel != null) running.panel.typing(on);
        });
    }

    @Override public void onCreate() {
        super.onCreate();
        Display display = getSystemService(DisplayManager.class).getDisplay(Display.DEFAULT_DISPLAY);
        context = createDisplayContext(display)
                .createWindowContext(WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY, null);
        windows = context.getSystemService(WindowManager.class);
        density = context.getResources().getDisplayMetrics().density;
        running = this;
        IntentFilter leaving = new IntentFilter(Intent.ACTION_CLOSE_SYSTEM_DIALOGS);
        if (Build.VERSION.SDK_INT >= 33) registerReceiver(leave, leaving, RECEIVER_EXPORTED);
        else registerReceiver(leave, leaving);
        MAIN.post(tick);
    }

    @Override public int onStartCommand(Intent intent, int flags, int id) {
        update();
        return START_NOT_STICKY;
    }

    @Override public IBinder onBind(Intent intent) { return null; }

    @Override public void onConfigurationChanged(Configuration configuration) {
        super.onConfigurationChanged(configuration);
        density = context.getResources().getDisplayMetrics().density;
        place();
    }

    @Override public void onDestroy() {
        running = null;
        unregisterReceiver(leave);
        MAIN.removeCallbacks(tick);
        hide();
        end();
        super.onDestroy();
    }

    /** Home and the recent apps are below the panel, so make room for them. */
    private final BroadcastReceiver leave = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) { close(); }
    };

    private final Runnable tick = new Runnable() {
        @Override public void run() {
            int status = status();
            if (status == GONE || !allowed(OverlayBubbleService.this)) {
                stopSelf();
                return;
            }
            if (bubble != null && status != BUSY) bubble.live(status == LIVE);
            // The screen can turn without a new configuration.
            place();
            MAIN.postDelayed(this, 1000);
        }
    };

    private int dp(float size) { return Math.round(size * density); }

    private WindowManager.LayoutParams window(int width, int height) {
        WindowManager.LayoutParams params = new WindowManager.LayoutParams(width, height,
                WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                        | WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL
                        | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN
                        | WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS
                        | WindowManager.LayoutParams.FLAG_HARDWARE_ACCELERATED,
                PixelFormat.TRANSLUCENT);
        params.gravity = Gravity.TOP | Gravity.LEFT;
        params.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
        // Positions count from the corner of the screen, also beside a camera.
        params.setFitInsetsTypes(0);
        params.setTitle("UniversalCheats");
        return params;
    }

    private void update() {
        if (trainerVisible || !allowed(this)) {
            hide();
        } else if (bubble == null) {
            bubble = new Bubble();
            bubble.live(status() == LIVE);
            place();
            windows.addView(bubble, bubble.params);
        }
    }

    private void hide() {
        close();
        if (bubble == null) return;
        bubble.settle(null);
        windows.removeView(bubble);
        bubble = null;
    }

    private void open() {
        if (panel != null) return;
        panel = new Panel();
        place();
        windows.addView(panel, panel.params);
    }

    private void close() {
        if (panel == null) return;
        Panel old = panel;
        panel = null;
        // Also destroys the surface, so nothing is drawn after this.
        windows.removeViewImmediate(old);
        place();
    }

    /** Puts the windows where they belong on this screen. */
    private void place() {
        if (bubble == null) return;
        WindowMetrics metrics = windows.getMaximumWindowMetrics();
        Rect screen = metrics.getBounds();
        WindowInsets insets = metrics.getWindowInsets();
        Insets bars = insets.getInsetsIgnoringVisibility(
                WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
        Insets camera = insets.getInsetsIgnoringVisibility(WindowInsets.Type.displayCutout());
        bubble.size = dp(56);
        bubble.area.set(camera.left, bars.top,
                screen.width() - camera.right - bubble.size, screen.height() - bars.bottom - bubble.size);
        int x = right ? bubble.area.right : bubble.area.left;
        int y = bubble.area.top + Math.round(height * bubble.area.height());
        if (panel != null) {
            // Most of a phone in either direction. The bubble moves to the free strip.
            boolean wide = screen.width() > screen.height();
            int panelWidth = Math.round(screen.width() * (wide ? .75f : .9f));
            // The least that every page of the trainer fits into.
            panelWidth = Math.max(panelWidth, Math.min(dp(340), screen.width()));
            int panelHeight = Math.round(screen.height() * (wide ? .9f : .75f));
            int left = (screen.width() - panelWidth) / 2, top = (screen.height() - panelHeight) / 2;
            panel.move(left, top, panelWidth, panelHeight);
            x = wide ? left + panelWidth + (left - bubble.size) / 2 : left + panelWidth - bubble.size;
            y = wide ? top : top - bubble.size - dp(6);
        }
        x = Math.max(bubble.area.left, Math.min(bubble.area.right, x));
        y = Math.max(bubble.area.top, Math.min(bubble.area.bottom, y));
        if (!bubble.dragged) bubble.settle(new Point(x, y));
    }

    /** The trainer's icon in a circle, with a dot for the connection. */
    private final class Bubble extends View {
        final WindowManager.LayoutParams params = window(dp(56), dp(56));
        /** Where its corner may be. */
        final Rect area = new Rect();
        int size = dp(56);
        boolean dragged;
        private final Drawable icon = getDrawable(getApplicationInfo().icon);
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path circle = new Path();
        private final int slop = ViewConfiguration.get(context).getScaledTouchSlop();
        private ValueAnimator animation;
        private final Point target = new Point();
        private boolean live;
        private float downX, downY;
        private int startX, startY;

        Bubble() {
            super(context);
            setContentDescription("UniversalCheats");
        }

        @Override protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
            // Dragging it away from the edge must not go back in the game.
            setSystemGestureExclusionRects(java.util.List.of(new Rect(0, 0, right - left, bottom - top)));
        }

        void live(boolean now) {
            if (live == now) return;
            live = now;
            invalidate();
        }

        /** Glides to a place. Null only stops where it is. */
        void settle(Point to) {
            if (to != null && to.equals(target) && params.width == size) return;
            if (animation != null) animation.cancel();
            animation = null;
            if (to == null) return;
            target.set(to.x, to.y);
            params.width = params.height = size;
            if (!isAttachedToWindow()) {
                params.x = to.x;
                params.y = to.y;
                return;
            }
            int fromX = params.x, fromY = params.y;
            animation = ValueAnimator.ofFloat(0, 1).setDuration(220);
            animation.setInterpolator(new android.view.animation.DecelerateInterpolator(1.6f));
            animation.addUpdateListener(a -> {
                float part = a.getAnimatedFraction();
                move(fromX + Math.round((to.x - fromX) * part), fromY + Math.round((to.y - fromY) * part));
            });
            animation.start();
        }

        private void move(int x, int y) {
            params.x = x;
            params.y = y;
            if (isAttachedToWindow()) windows.updateViewLayout(this, params);
        }

        @Override protected void onDraw(Canvas canvas) {
            float middle = getWidth() / 2f, line = dp(1.5f);
            circle.reset();
            circle.addCircle(middle, middle, middle - line / 2, Path.Direction.CW);
            canvas.save();
            canvas.clipPath(circle);
            if (icon instanceof AdaptiveIconDrawable) {
                // Its layers reach a quarter beyond the visible part on every side.
                int extra = getWidth() / 4;
                AdaptiveIconDrawable layers = (AdaptiveIconDrawable) icon;
                for (Drawable layer : new Drawable[]{layers.getBackground(), layers.getForeground()}) {
                    if (layer == null) continue;
                    layer.setBounds(-extra, -extra, getWidth() + extra, getHeight() + extra);
                    layer.draw(canvas);
                }
            } else {
                icon.setBounds(0, 0, getWidth(), getHeight());
                icon.draw(canvas);
            }
            canvas.restore();
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(line);
            paint.setColor(0xFF38BDF8);
            canvas.drawPath(circle, paint);
            float dot = dp(6.5f), at = middle + (middle - dot) * .72f;
            paint.setStyle(Paint.Style.FILL);
            paint.setColor(0xFF0D1017);
            canvas.drawCircle(at, at, dot + dp(2), paint);
            paint.setColor(live ? 0xFF34D399 : 0xFFFBBF24);
            canvas.drawCircle(at, at, dot, paint);
        }

        @Override public boolean performClick() {
            super.performClick();
            if (panel == null) open(); else close();
            return true;
        }

        @Override public boolean onTouchEvent(MotionEvent event) {
            float x = event.getRawX(), y = event.getRawY();
            switch (event.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    downX = x;
                    downY = y;
                    startX = params.x;
                    startY = params.y;
                    return true;
                case MotionEvent.ACTION_MOVE:
                    // Beside the panel it only closes it.
                    if (panel != null) return true;
                    if (!dragged && Math.hypot(x - downX, y - downY) < slop) return true;
                    if (!dragged) settle(null);
                    dragged = true;
                    move(Math.max(area.left, Math.min(area.right, startX + Math.round(x - downX))),
                            Math.max(area.top, Math.min(area.bottom, startY + Math.round(y - downY))));
                    return true;
                case MotionEvent.ACTION_UP:
                case MotionEvent.ACTION_CANCEL:
                    if (dragged) {
                        dragged = false;
                        right = params.x > area.centerX();
                        height = area.height() <= 0 ? 0 : (params.y - area.top) / (float) area.height();
                        target.set(params.x, params.y);
                        place();
                    } else if (event.getActionMasked() == MotionEvent.ACTION_UP) {
                        performClick();
                    }
                    return true;
                default:
                    return super.onTouchEvent(event);
            }
        }
    }

    /** The surface of the trainer. Rust draws on it and gets its touches. */
    private final class Panel extends SurfaceView implements SurfaceHolder.Callback {
        final WindowManager.LayoutParams params = window(1, 1);
        private final InputMethodManager input = getSystemService(InputMethodManager.class);
        private boolean typing, shown;

        Panel() {
            super(context);
            params.flags |= WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH;
            // The page moves up by itself while the keyboard is open.
            params.softInputMode = WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE;
            setFocusableInTouchMode(true);
            // The corners are round.
            setZOrderOnTop(true);
            getHolder().setFormat(PixelFormat.RGBA_8888);
            getHolder().addCallback(this);
            setOnApplyWindowInsetsListener((view, insets) -> {
                keyboard(insets.getInsets(WindowInsets.Type.ime()).bottom);
                boolean visible = insets.isVisible(WindowInsets.Type.ime());
                // Closed by the user, so the game gets the focus back.
                if (shown && !visible && typing) blur();
                shown = visible;
                return insets;
            });
        }

        void move(int x, int y, int width, int height) {
            if (params.x == x && params.y == y && params.width == width && params.height == height) return;
            params.x = x;
            params.y = y;
            params.width = width;
            params.height = height;
            if (isAttachedToWindow()) windows.updateViewLayout(this, params);
        }

        /** Many games pause without the focus, so take it only for the keyboard. */
        void typing(boolean on) {
            if (typing != on) {
                typing = on;
                params.flags ^= WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE;
                if (!on) input.hideSoftInputFromWindow(getWindowToken(), 0);
                windows.updateViewLayout(this, params);
            }
            if (on) {
                requestFocus();
                if (hasWindowFocus()) input.showSoftInput(this, 0);
            }
        }

        @Override public void onWindowFocusChanged(boolean focused) {
            super.onWindowFocusChanged(focused);
            if (!typing) return;
            if (focused) input.showSoftInput(this, 0); else blur();
        }

        @Override public void surfaceCreated(SurfaceHolder holder) {}

        @Override public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
            surface(holder.getSurface(), width, height, density);
        }

        @Override public void surfaceDestroyed(SurfaceHolder holder) { surface(null, 0, 0, 0); }

        @Override public boolean onTouchEvent(MotionEvent event) {
            int index = event.getActionIndex();
            switch (event.getActionMasked()) {
                case MotionEvent.ACTION_OUTSIDE:
                    if (typing) blur();
                    return false;
                case MotionEvent.ACTION_DOWN:
                case MotionEvent.ACTION_POINTER_DOWN:
                    touch(START, event.getPointerId(index), event.getX(index), event.getY(index));
                    return true;
                case MotionEvent.ACTION_MOVE:
                    for (int i = 0; i < event.getPointerCount(); i++)
                        touch(MOVE, event.getPointerId(i), event.getX(i), event.getY(i));
                    return true;
                case MotionEvent.ACTION_UP:
                case MotionEvent.ACTION_POINTER_UP:
                    touch(END, event.getPointerId(index), event.getX(index), event.getY(index));
                    return true;
                case MotionEvent.ACTION_CANCEL:
                    for (int i = 0; i < event.getPointerCount(); i++)
                        touch(CANCEL, event.getPointerId(i), event.getX(i), event.getY(i));
                    return true;
                default:
                    return super.onTouchEvent(event);
            }
        }

        @Override public boolean onKeyDown(int code, KeyEvent event) {
            if (code == KeyEvent.KEYCODE_BACK) {
                blur();
                return true;
            }
            int letter = event.getUnicodeChar();
            if (letter >= ' ' && (letter & KeyCharacterMap.COMBINING_ACCENT) == 0)
                type(new String(Character.toChars(letter)), 0);
            else key(code);
            return !event.isSystem();
        }

        @Override public boolean onCheckIsTextEditor() { return true; }

        @Override public InputConnection onCreateInputConnection(EditorInfo info) {
            // Without suggestions, as the text field cannot show or replace them.
            info.inputType = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
                    | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
            info.imeOptions = EditorInfo.IME_ACTION_DONE | EditorInfo.IME_FLAG_NO_EXTRACT_UI
                    | EditorInfo.IME_FLAG_NO_FULLSCREEN;
            return new Typing(this);
        }
    }

    /** Passes on what the keyboard types. Unfinished words are typed again. */
    private static final class Typing extends BaseInputConnection {
        private int unfinished;

        Typing(View view) { super(view, false); }

        private boolean replace(CharSequence text, boolean finished) {
            type(text.toString(), unfinished);
            unfinished = finished ? 0 : Character.codePointCount(text, 0, text.length());
            return true;
        }

        @Override public boolean commitText(CharSequence text, int cursor) {
            // Some keyboards send the Enter key as text.
            if (text.toString().equals("\n")) key(KeyEvent.KEYCODE_ENTER); else replace(text, true);
            return true;
        }

        @Override public boolean setComposingText(CharSequence text, int cursor) { return replace(text, false); }

        @Override public boolean finishComposingText() {
            unfinished = 0;
            return true;
        }

        @Override public boolean deleteSurroundingText(int before, int after) {
            type("", before);
            unfinished = Math.max(0, unfinished - before);
            return true;
        }

        @Override public boolean performEditorAction(int action) {
            key(KeyEvent.KEYCODE_ENTER);
            return true;
        }
    }
}
