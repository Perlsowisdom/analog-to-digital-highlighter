package io.github.perlsowisdom.highlighter;

import android.app.Application;

import com.chaquo.python.PyObject;
import com.chaquo.python.Python;
import com.chaquo.python.android.AndroidPlatform;

/** Runs the shared Python part once, however often the screen is made anew. */
public class App extends Application {
    private String address;

    /** The address of the app's page. Takes a moment the first time. */
    synchronized String open() {
        if (address == null) {
            if (!Python.isStarted()) Python.start(new AndroidPlatform(this));
            PyObject phone = Python.getInstance().getModule("phone");
            address = phone.callAttr("open_app", this).toString();
        }
        return address;
    }
}
