package com.crabaret.hub;

import android.content.Context;
import android.content.SharedPreferences;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;
import android.util.Log;
import java.security.KeyStore;
import java.security.SecureRandom;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/** 32 bytes with which modules encrypt what is private in their settings. Saved only encrypted, by a key that cannot leave the Keystore. */
final class Secret {
    private static final String ALIAS = "module-secret", SAVED = "secret", WAY = "AES/GCM/NoPadding";

    /** As hexadecimal digits, or null when the Keystore does not work: modules then keep what is already encrypted as it is. */
    static synchronized String get(Context c) {
        try {
            SharedPreferences p = c.getSharedPreferences("hub", 0);
            KeyStore store = KeyStore.getInstance("AndroidKeyStore");
            store.load(null);
            String saved = p.getString(SAVED, null);
            SecretKey key = (SecretKey) store.getKey(ALIAS, null);
            Cipher cipher = Cipher.getInstance(WAY);
            byte[] secret;
            if (saved != null && key != null) {
                byte[] b = Base64.decode(saved, Base64.NO_WRAP);
                cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, b, 0, 12));
                secret = cipher.doFinal(b, 12, b.length - 12);
            } else {
                KeyGenerator g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
                g.init(new KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT).setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).setKeySize(256).build());
                cipher.init(Cipher.ENCRYPT_MODE, g.generateKey());
                secret = new byte[32];
                new SecureRandom().nextBytes(secret);
                byte[] iv = cipher.getIV(), text = cipher.doFinal(secret), all = new byte[iv.length + text.length];
                if (iv.length != 12) throw new IllegalStateException("unexpected length");
                System.arraycopy(iv, 0, all, 0, iv.length);
                System.arraycopy(text, 0, all, iv.length, text.length);
                if (!p.edit().putString(SAVED, Base64.encodeToString(all, Base64.NO_WRAP)).commit()) return null;
            }
            StringBuilder o = new StringBuilder();
            for (byte x : secret) o.append(String.format("%02x", x));
            return o.toString();
        } catch (Exception e) {
            Log.w("Crabaret", "the Keystore cannot be used: " + e.getClass().getSimpleName());
            return null;
        }
    }
    private Secret() { }
}
