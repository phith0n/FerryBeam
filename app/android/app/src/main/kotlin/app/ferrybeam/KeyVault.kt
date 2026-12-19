package app.ferrybeam

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.File
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Keeps the key-encryption key (KEK) that seals the device identity key.
 *
 * The KEK is 32 random bytes stored in `files/kek.bin`, encrypted with
 * AES-256-GCM under a key that never leaves the Android Keystore. The
 * unwrapped KEK is handed to Rust (`rust/src/keys.rs`), which seals the
 * identity key with it. Doing the Keystore part here keeps all Java calls on
 * Java threads; the core asks its key protector from Tokio threads.
 *
 * File layout: 12-byte GCM IV, then ciphertext + 16-byte tag.
 */
object KeyVault {
    // Keystore entries are per app already; the dev app (test hooks,
    // app.ferrybeam.dev) also uses its own alias so nothing is ever shared.
    private val ALIAS =
        if (BuildConfig.FB_TEST_HOOKS) "ferrybeam_dev_kek_wrap" else "ferrybeam_kek_wrap"
    private const val FILE = "kek.bin"
    private const val IV_BYTES = 12

    @Synchronized
    fun keyEncryptionKey(context: Context): ByteArray {
        val file = File(context.filesDir, FILE)
        val wrapping = wrappingKey()
        if (file.exists()) {
            val blob = file.readBytes()
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(
                Cipher.DECRYPT_MODE,
                wrapping,
                GCMParameterSpec(128, blob, 0, IV_BYTES),
            )
            return cipher.doFinal(blob, IV_BYTES, blob.size - IV_BYTES)
        }
        val kek = ByteArray(32).also { SecureRandom().nextBytes(it) }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, wrapping)
        val sealed = cipher.iv + cipher.doFinal(kek)
        val tmp = File(context.filesDir, "$FILE.tmp")
        tmp.writeBytes(sealed)
        if (!tmp.renameTo(file)) throw IllegalStateException("could not store $FILE")
        return kek
    }

    private fun wrappingKey(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(
            KeyGenParameterSpec.Builder(
                ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }
}
