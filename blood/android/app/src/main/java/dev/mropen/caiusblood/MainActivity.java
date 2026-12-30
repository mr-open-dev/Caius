package dev.mropen.caiusblood;

import android.app.Activity;
import android.os.Bundle;
import android.webkit.WebView;

import java.io.File;
import java.net.InetSocketAddress;
import java.net.Socket;

/**
 * Starts the Blood desktop shell and shows the page it serves. That is the whole file on purpose.
 *
 * Nothing here decides what Caius may do: no message handling, no link checking, no page rendering.
 * The Blood binary does all of it and listens on this phone's own loopback address, so the WebView can
 * only ever reach that one port. The Rust app wraps the same three commands in a Tauri window; a Tauri
 * webview cannot be built from Blood source, so this is the smallest honest container for the same
 * program.
 */
public class MainActivity extends Activity {
    /** Must match the PORT handed to the binary below; the shell binds loopback only. */
    private static final int PORT = 39017;
    /** The Blood binary, packaged as a native library so the installer keeps it executable. */
    private static final String BINARY = "libcaius_blood.so";

    private Process shell;

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        final WebView view = new WebView(this);
        view.getSettings().setJavaScriptEnabled(true);
        setContentView(view);
        new Thread(new Runnable() {
            @Override
            public void run() {
                boot(view);
            }
        }).start();
    }

    private void boot(final WebView view) {
        String why = start();
        if (why == null && waitsForShell()) {
            show(view, "http://127.0.0.1:" + PORT + "/", true);
            return;
        }
        show(view, failure(why), false);
    }

    /** Returns null when the binary is running, and the reason it is not otherwise. */
    private String start() {
        File bin = new File(getApplicationInfo().nativeLibraryDir, BINARY);
        if (!bin.canRead()) {
            return "No Blood binary was packed into this APK. It looked in " + bin + ".";
        }
        try {
            ProcessBuilder pb = new ProcessBuilder(bin.getAbsolutePath());
            pb.environment().put("PORT", String.valueOf(PORT));
            pb.environment().put("CAIUS_HOME", getFilesDir().getAbsolutePath());
            pb.redirectErrorStream(true);
            pb.redirectOutput(new File(getCacheDir(), "shell.log"));
            shell = pb.start();
            return null;
        } catch (Exception e) {
            return "The Blood binary would not start: " + e.getMessage();
        }
    }

    /** Gives the shell a few seconds to bind its port, which is all the readiness check there is. */
    private boolean waitsForShell() {
        for (int i = 0; i < 100; i++) {
            try (Socket socket = new Socket()) {
                socket.connect(new InetSocketAddress("127.0.0.1", PORT), 250);
                return true;
            } catch (Exception e) {
                try {
                    Thread.sleep(100L);
                } catch (InterruptedException ignored) {
                    return false;
                }
            }
        }
        return false;
    }

    private void show(final WebView view, final String what, final boolean isUrl) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (isUrl) {
                    view.loadUrl(what);
                } else {
                    view.loadDataWithBaseURL(null, what, "text/html", "utf-8", null);
                }
            }
        });
    }

    private String failure(String why) {
        return "<!doctype html><html><head><meta charset=\"utf-8\">"
                + "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">"
                + "<style>body{font:16px/1.5 sans-serif;margin:24px;max-width:34rem}code{background:#eee;padding:2px 4px}</style>"
                + "<title>Caius</title></head><body><h1>Caius</h1><p>" + escape(why)
                + "</p><p>The Blood shell is a program that listens on this phone by itself. Build it with"
                + " <code>blood build caius.desktop.main --target android-arm64</code> and put the result at"
                + " <code>app/src/main/jniLibs/arm64-v8a/" + BINARY + "</code> before assembling.</p></body></html>";
    }

    private static String escape(String s) {
        if (s == null) {
            return "unknown reason";
        }
        return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;");
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        if (shell != null) {
            shell.destroy();
        }
    }
}
