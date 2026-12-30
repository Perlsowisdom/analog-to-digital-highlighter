package io.github.perlsowisdom.highlighter;

import android.content.Context;
import android.content.SharedPreferences;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;

import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.KeyStore;
import java.util.Arrays;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/** The sign-ins, encrypted with a key that never leaves the phone's key store. Rust calls get and put. */
public class Secrets {
    private static final String KEY = "sign-ins", HOW = "AES/GCM/NoPadding";
    private final SharedPreferences kept;

    public Secrets(Context context) {
        kept = context.getSharedPreferences("secrets", Context.MODE_PRIVATE);
    }

    private SecretKey key() throws Exception {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        if (!store.containsAlias(KEY)) {
            KeyGenerator maker = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
            maker.init(new KeyGenParameterSpec.Builder(KEY, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build());
            maker.generateKey();
        }
        return (SecretKey) store.getKey(KEY, null);
    }

    public synchronized String get(String name) throws Exception {
        String stored = kept.getString(name, null);
        if (stored == null) return null;
        byte[] data = Base64.decode(stored, Base64.NO_WRAP);
        try {
            Cipher cipher = Cipher.getInstance(HOW);
            cipher.init(Cipher.DECRYPT_MODE, key(), new GCMParameterSpec(128, data, 0, 12));
            return new String(cipher.doFinal(data, 12, data.length - 12), StandardCharsets.UTF_8);
        } catch (GeneralSecurityException e) {      // the phone lost its key: sign in again
            kept.edit().remove(name).commit();
            return null;
        }
    }

    public synchronized void put(String name, String value) throws Exception {
        if (value == null) {
            kept.edit().remove(name).commit();
            return;
        }
        Cipher cipher = Cipher.getInstance(HOW);
        cipher.init(Cipher.ENCRYPT_MODE, key());
        byte[] hidden = cipher.doFinal(value.getBytes(StandardCharsets.UTF_8)), start = cipher.getIV();
        byte[] all = Arrays.copyOf(start, start.length + hidden.length);
        System.arraycopy(hidden, 0, all, start.length, hidden.length);
        kept.edit().putString(name, Base64.encodeToString(all, Base64.NO_WRAP)).commit();
    }
}
