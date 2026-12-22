package ai.vetro

import android.database.sqlite.SQLiteDatabase
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.ByteArrayOutputStream
import java.io.File
import java.security.KeyStore
import java.security.MessageDigest
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.serialization.json.Json

internal actual fun historyCache(profile: DeviceConnection): HistoryCache? {
    val context = AndroidPlatformHolder.appContext?.get()?.applicationContext ?: return null
    val binding = profile.address + "\u0000" + (profile.token.ifBlank { profile.tunnel })
    val digest = MessageDigest.getInstance("SHA-256").digest(binding.encodeToByteArray())
    val alias = "vetro.history." + digest.joinToString("") { "%02x".format(it) }
    return PhoneCache(alias, File(context.noBackupFilesDir, "$alias.db"))
}

// Android's CursorWindow may be smaller than a long conversation.
private const val CHUNK = 256 * 1024
private val SCREEN = "screen".encodeToByteArray()

private class PhoneCache(val alias: String, val file: File) : HistoryCache {
    private var removed = false
    private fun store() = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    private val key by lazy {
        store().getKey(alias, null) as? SecretKey ?: KeyGenerator.getInstance("AES", "AndroidKeyStore").run {
            init(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setKeySize(256).setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build())
            generateKey()
        }
    }

    @Synchronized private fun <T> db(block: (SQLiteDatabase) -> T): T {
        check(!removed)
        return SQLiteDatabase.openOrCreateDatabase(file, null).use {
            it.execSQL("CREATE TABLE IF NOT EXISTS sync(epoch TEXT, seq INTEGER, date INTEGER)")
            it.execSQL("CREATE TABLE IF NOT EXISTS parts(id TEXT, part INTEGER, data BLOB, PRIMARY KEY(id,part))")
            it.execSQL("CREATE TABLE IF NOT EXISTS screen(part INTEGER PRIMARY KEY, data BLOB)")
            block(it)
        }
    }

    override fun saveScreen(json: String) = db { db ->
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key)
        cipher.updateAAD(SCREEN)
        val bytes = cipher.iv + cipher.doFinal(json.encodeToByteArray())
        db.beginTransaction()
        try {
            db.delete("screen", null, null)
            for (offset in bytes.indices step CHUNK) db.execSQL("INSERT INTO screen VALUES(?,?)",
                arrayOf<Any>(offset, bytes.copyOfRange(offset, minOf(bytes.size, offset + CHUNK))))
            db.setTransactionSuccessful()
        } finally { db.endTransaction() }
    }

    override fun screen(): String? = db { db ->
        val buffer = ByteArrayOutputStream()
        db.rawQuery("SELECT data FROM screen ORDER BY part", null).use { while (it.moveToNext()) buffer.write(it.getBlob(0)) }
        val bytes = buffer.toByteArray()
        if (bytes.size <= 12) null else {
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, bytes, 0, 12))
            cipher.updateAAD(SCREEN)
            cipher.doFinal(bytes, 12, bytes.size - 12).decodeToString()
        }
    }

    override fun position() = db { db ->
        db.rawQuery("SELECT epoch,seq FROM sync", null).use {
            if (it.moveToFirst()) it.getString(0) to it.getLong(1) else "" to 0L
        }
    }

    override fun apply(page: HistoryDelta) = db { db ->
        db.beginTransaction()
        try {
            if (page.reset) db.delete("parts", null, null)
            for (id in page.removed) db.delete("parts", "id=?", arrayOf(id))
            for (chat in page.chats) {
                val clean = chat.copy(turns = chat.turns.map { it.copy(text = plainMessage(it.text)) })
                val cipher = Cipher.getInstance("AES/GCM/NoPadding")
                cipher.init(Cipher.ENCRYPT_MODE, key)
                cipher.updateAAD(chat.id.encodeToByteArray())
                val bytes = cipher.iv + cipher.doFinal(Json.encodeToString(clean).encodeToByteArray())
                db.delete("parts", "id=?", arrayOf(chat.id))
                for (offset in bytes.indices step CHUNK) db.execSQL("INSERT INTO parts VALUES(?,?,?)",
                    arrayOf<Any>(chat.id, offset, bytes.copyOfRange(offset, minOf(bytes.size, offset + CHUNK))))
            }
            db.delete("sync", null, null)
            db.execSQL("INSERT INTO sync VALUES(?,?,?)", arrayOf<Any>(page.epoch, page.cursor, System.currentTimeMillis()))
            db.setTransactionSuccessful()
        } finally { db.endTransaction() }
    }

    override fun read() = db { db ->
        val date = db.rawQuery("SELECT date FROM sync", null).use { if (it.moveToFirst()) it.getLong(0) else 0L }
        val chats = mutableListOf<SavedChat>()
        db.rawQuery("SELECT id,data FROM parts ORDER BY id,part", null).use { rows ->
            var more = rows.moveToFirst()
            while (more) {
                val id = rows.getString(0)
                val buffer = ByteArrayOutputStream()
                do {
                    buffer.write(rows.getBlob(1))
                    more = rows.moveToNext()
                } while (more && rows.getString(0) == id)
                val bytes = buffer.toByteArray()
                val cipher = Cipher.getInstance("AES/GCM/NoPadding")
                cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, bytes, 0, 12))
                cipher.updateAAD(id.encodeToByteArray())
                chats.add(Json.decodeFromString<SavedChat>(cipher.doFinal(bytes, 12, bytes.size - 12).decodeToString()))
            }
        }
        SavedHistory(date, chats)
    }

    @Synchronized override fun erase() {
        removed = true
        SQLiteDatabase.deleteDatabase(file)
        store().deleteEntry(alias)
    }
}
