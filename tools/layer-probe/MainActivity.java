package dev.svr2k.layerprobe;

public final class MainActivity extends android.app.Activity {
    private native void runProbe();
    private native void select(int mode);

    @Override public void onCreate(android.os.Bundle saved) {
        super.onCreate(saved);
        getWindow().addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        System.loadLibrary("openxr_loader");
        System.loadLibrary("layerprobe");
        select(getIntent().getIntExtra("mode", -1));
        new Thread(() -> {
            try { runProbe(); }
            finally { runOnUiThread(this::finish); }
        }, "LayerProbe").start();
    }

    @Override public void onNewIntent(android.content.Intent intent) {
        super.onNewIntent(intent);
        select(intent.getIntExtra("mode", -1));
    }

    @Override public void onDestroy() {
        select(-2);
        super.onDestroy();
    }
}
