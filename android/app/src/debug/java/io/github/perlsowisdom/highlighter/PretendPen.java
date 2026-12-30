package io.github.perlsowisdom.highlighter;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.util.Base64;

import com.chaquo.python.Python;

/** adb shell am broadcast -n io.github.perlsowisdom.analogtodigital/io.github.perlsowisdom.highlighter.PretendPen --es scan BASE64 */
public class PretendPen extends BroadcastReceiver {
    @Override public void onReceive(Context context, Intent intent) {
        byte[] scan = Base64.decode(intent.getStringExtra("scan"), Base64.DEFAULT);
        Python.getInstance().getModule("phone").get("the_pen").callAttr("take", (Object) scan);
    }
}
