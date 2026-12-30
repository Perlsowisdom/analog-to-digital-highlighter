package io.github.perlsowisdom.highlighter;

import android.app.Application;
import android.util.Log;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.InputStream;

/** Runs the shared part once, however often the screen is made anew. */
public class App extends Application {
    private String address;

    /** The address of the app's page. Takes a moment the first time. */
    synchronized String open() {
        if (address == null) {
            String libraries = getApplicationInfo().nativeLibraryDir;
            boolean store = "com.android.vending".equals(getPackageManager().getInstallerPackageName(getPackageName()));
            address = Core.open(new PenLink(this), new Secrets(this), new File(getFilesDir(), "highlighter").getPath(),
                    libraries, store);
            new Thread(() -> getReady(libraries)).start();
        }
        return address;
    }

    private void getReady(String libraries) {
        try (InputStream in = getAssets().open("recognise.onnx")) {
            ByteArrayOutputStream all = new ByteArrayOutputStream(Math.max(in.available(), 1 << 16));
            byte[] part = new byte[1 << 16];
            for (int n; (n = in.read(part)) > 0; ) all.write(part, 0, n);
            Core.ready(libraries, all.toByteArray());
        } catch (Exception e) {
            Log.e("highlighter", "The recognition didn't load", e);
        }
        // Up to version 0.2 the app was in Python, which unpacked itself here.
        remove(new File(getFilesDir(), "chaquopy"));
        remove(new File(getCacheDir(), "chaquopy"));
    }

    private static void remove(File what) {
        File[] inside = what.listFiles();
        if (inside != null) for (File file : inside) remove(file);
        what.delete();
    }
}
