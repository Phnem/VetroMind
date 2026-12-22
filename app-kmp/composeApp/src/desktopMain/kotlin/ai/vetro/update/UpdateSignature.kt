package ai.vetro.update

import java.io.File
import java.security.KeyFactory
import java.security.MessageDigest
import java.security.PublicKey
import java.security.Signature
import java.security.spec.X509EncodedKeySpec
import java.util.Base64

/**
 * A silent package is put in place without anyone looking, so GitHub's word is not enough: it must be signed
 * with the key that stays with the publisher. tools/SignUpdate.java writes the same message.
 */
internal object UpdateSignature {
    private const val PUBLIC_KEY =
        "MHYwEAYHKoZIzj0CAQYFK4EEACIDYgAEdg0QZpVW6JGzGcUlUFSMb6Ubm0rHnBih1sdy0o2PVptyJMjrxDxJ7R+4YK3mVq82kFEtM6NXKOH6oYSECAI9M+OtbETAMo6v+wBC346OshgVtG+nfCf6InHVYyMcgLMa"

    val publicKey: PublicKey by lazy {
        KeyFactory.getInstance("EC").generatePublic(X509EncodedKeySpec(Base64.getDecoder().decode(PUBLIC_KEY)))
    }

    fun matches(file: File, tag: String, signatureBase64: String, key: PublicKey = publicKey): Boolean = runCatching {
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buffer = ByteArray(1 shl 16)
            while (true) {
                val read = input.read(buffer)
                if (read < 0) break
                digest.update(buffer, 0, read)
            }
        }
        val hex = digest.digest().joinToString("") { "%02x".format(it) }
        Signature.getInstance("SHA384withECDSA").run {
            initVerify(key)
            update("vetro-mind\nwindows\n$tag\n$hex\n".toByteArray())
            verify(Base64.getDecoder().decode(signatureBase64.trim()))
        }
    }.getOrDefault(false)
}
