package io.github.perlsowisdom.highlighter;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileNotFoundException;

/** Hands the saved pen recording, and nothing else, to the app the person shares it with. */
public class Recordings extends ContentProvider {
    static final Uri ADDRESS = Uri.parse("content://io.github.perlsowisdom.analogtodigital.recordings/pen-recording.json");

    static File file(Context context) {
        return new File(context.getCacheDir(), "pen-recording.json");
    }

    @Override public boolean onCreate() { return true; }

    @Override public String getType(Uri uri) { return "application/json"; }

    @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        if (!uri.equals(ADDRESS) || !mode.equals("r")) throw new FileNotFoundException();
        return ParcelFileDescriptor.open(file(getContext()), ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override public Cursor query(Uri uri, String[] columns, String where, String[] with, String order) {
        MatrixCursor answer = new MatrixCursor(new String[]{OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE});
        if (uri.equals(ADDRESS)) answer.addRow(new Object[]{"pen-recording.json", file(getContext()).length()});
        return answer;
    }

    @Override public Uri insert(Uri uri, ContentValues values) { return null; }

    @Override public int delete(Uri uri, String where, String[] with) { return 0; }

    @Override public int update(Uri uri, ContentValues values, String where, String[] with) { return 0; }
}
