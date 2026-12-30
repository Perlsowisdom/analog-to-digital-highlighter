package io.github.perlsowisdom.highlighter;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.webkit.JavascriptInterface;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.TextView;

import java.io.FileOutputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;

/** The app's page, full screen. */
public class MainActivity extends Activity {
    private static final int FILE = 1, BLUETOOTH = 2;
    private WebView web;
    private ValueCallback<Uri[]> chosen;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        TextView wait = new TextView(this);
        wait.setText("Starting…");
        wait.setTextSize(18);
        wait.setGravity(android.view.Gravity.CENTER);
        setContentView(wait);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);      // the pen needs the app open
        if (android.os.Build.VERSION.SDK_INT >= 33)         // Android 16 and later no longer call onBackPressed
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::back);
        if (!PenLink.allowed(this)) requestPermissions(PenLink.permissions(), BLUETOOTH);
        new Thread(() -> {
            try {
                String address = ((App) getApplication()).open();
                runOnUiThread(() -> show(address));
            } catch (Throwable e) {
                android.util.Log.e("highlighter", "start", e);
                runOnUiThread(() -> wait.setText("The app couldn't start:\n" + e.getMessage()));
            }
        }).start();
    }

    private void show(String address) {
        if (isDestroyed()) return;
        web = new WebView(this);
        WebView.setWebContentsDebuggingEnabled(
                (getApplicationInfo().flags & android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE) != 0);
        web.getSettings().setJavaScriptEnabled(true);
        web.getSettings().setDomStorageEnabled(true);
        web.getSettings().setAllowFileAccess(false);
        web.getSettings().setAllowContentAccess(true);
        web.addJavascriptInterface(new Phone(), "Phone");
        Uri own = Uri.parse(address);
        web.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                Uri to = request.getUrl();
                if (own.getAuthority().equals(to.getAuthority())) return false;
                if ("https".equals(to.getScheme())) try {           // other sites open in the browser
                    startActivity(new Intent(Intent.ACTION_VIEW, to));
                } catch (ActivityNotFoundException ignored) {
                }
                return true;
            }

            @Override public boolean onRenderProcessGone(WebView view, android.webkit.RenderProcessGoneDetail detail) {
                view.destroy();             // Android took the page's memory: show it anew
                web = null;
                show(address);
                return true;
            }
        });
        web.setWebChromeClient(new WebChromeClient() {
            @Override public boolean onShowFileChooser(WebView view, ValueCallback<Uri[]> answer, FileChooserParams how) {
                if (chosen != null) chosen.onReceiveValue(null);
                chosen = answer;
                boolean text = java.util.Arrays.asList(how.getAcceptTypes()).contains("text/plain");
                Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                        .putExtra(Intent.EXTRA_MIME_TYPES, text
                                ? new String[]{"text/plain", "application/octet-stream"}
                                : new String[]{"application/epub+zip", "application/pdf", "application/octet-stream"});
                try {
                    startActivityForResult(pick, FILE);
                } catch (ActivityNotFoundException e) {
                    chosen = null;
                    return false;
                }
                return true;
            }
        });
        // Clear of the status bar, the navigation bar, a notch and the keyboard.
        web.setOnApplyWindowInsetsListener((view, in) -> in);
        android.widget.FrameLayout frame = new android.widget.FrameLayout(this);
        frame.setOnApplyWindowInsetsListener((view, in) -> {
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                android.graphics.Insets edge = in.getInsets(WindowInsets.Type.systemBars()
                        | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                view.setPadding(edge.left, edge.top, edge.right, edge.bottom);
                return WindowInsets.CONSUMED;
            }
            view.setPadding(in.getSystemWindowInsetLeft(), in.getSystemWindowInsetTop(),
                    in.getSystemWindowInsetRight(), in.getSystemWindowInsetBottom());
            return in.consumeSystemWindowInsets();
        });
        frame.addView(web);
        setContentView(frame);
        web.requestFocus();             // for a pen that types
        web.loadUrl(address);
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        if (request == FILE && chosen != null) {
            chosen.onReceiveValue(result == RESULT_OK && data != null && data.getData() != null
                    ? new Uri[]{data.getData()} : null);
            chosen = null;
        }
    }

    @Override public void onBackPressed() {
        back();
    }

    /** One screen back, and from the first one out of the app, which keeps the book and the scans. */
    private void back() {
        if (web == null) {
            moveTaskToBack(true);
            return;
        }
        // The page knows its own screens. WebView.canGoBack leaves out those that opened without a tap.
        web.evaluateJavascript("typeof at === 'object' && at.depth > 0 && (back(), true)", went -> {
            if (!"true".equals(went)) moveTaskToBack(true);
        });
    }

    @Override protected void onDestroy() {
        if (web != null) web.destroy();
        super.onDestroy();
    }

    /** What the page can ask of the phone. */
    private class Phone {
        @JavascriptInterface public void share(String name, String text) throws Exception {
            try (OutputStream out = new FileOutputStream(Recordings.file(MainActivity.this))) {
                out.write(text.getBytes(StandardCharsets.UTF_8));
            }
            Intent send = new Intent(Intent.ACTION_SEND).setType("application/json")
                    .putExtra(Intent.EXTRA_STREAM, Recordings.ADDRESS).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            send.setClipData(android.content.ClipData.newRawUri("", Recordings.ADDRESS));
            startActivity(Intent.createChooser(send, name));
        }
    }
}
