package ai.vetro.trust

import java.security.MessageDigest
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * RFC 9180 HPKE Base mode:
 * - KEM: DHKEM(X25519, HKDF-SHA256) (0x0020)
 * - KDF: HKDF-SHA256 (0x0001)
 * - AEAD: AES-256-GCM (0x0002)
 *
 * Produces byte-for-byte identical outputs to `core-daemon/src/trust/hpke.rs`.
 */
object HpkeRfc9180 {
    const val KEM_ID_X25519_SHA256: Int = 0x0020
    const val KDF_ID_HKDF_SHA256: Int = 0x0001
    const val AEAD_ID_AES_256_GCM: Int = 0x0002

    private const val MODE_BASE: Byte = 0x00
    private const val NK = 32
    private const val NN = 12
    private const val NSECRET = 32

    private val SUITE_ID_KEM = byteArrayOf(
        'K'.code.toByte(), 'E'.code.toByte(), 'M'.code.toByte(),
        0x00, 0x20,
    )
    private val SUITE_ID_HPKE = byteArrayOf(
        'H'.code.toByte(), 'P'.code.toByte(), 'K'.code.toByte(), 'E'.code.toByte(),
        0x00, 0x20, 0x00, 0x01, 0x00, 0x02,
    )
    private val HPKE_V1 = "HPKE-v1".encodeToByteArray()
    private val rng = SecureRandom()

    private fun hmacSha256(key: ByteArray, data: ByteArray): ByteArray {
        val mac = Mac.getInstance("HmacSHA256")
        val k = if (key.isEmpty()) ByteArray(32) else key
        mac.init(SecretKeySpec(k, "HmacSHA256"))
        return mac.doFinal(data)
    }

    private fun labeledExtract(salt: ByteArray, suiteId: ByteArray, label: String, ikm: ByteArray): ByteArray {
        val labelBytes = label.encodeToByteArray()
        val labeledIkm = ByteArray(HPKE_V1.size + suiteId.size + labelBytes.size + ikm.size)
        var pos = 0
        HPKE_V1.copyInto(labeledIkm, pos); pos += HPKE_V1.size
        suiteId.copyInto(labeledIkm, pos); pos += suiteId.size
        labelBytes.copyInto(labeledIkm, pos); pos += labelBytes.size
        ikm.copyInto(labeledIkm, pos)
        try {
            return hmacSha256(salt, labeledIkm)
        } finally {
            labeledIkm.fill(0)
        }
    }

    private fun labeledExpand(prk: ByteArray, suiteId: ByteArray, label: String, info: ByteArray, len: Int): ByteArray {
        require(len in 0..65535) { "Invalid HPKE expand length" }
        val labelBytes = label.encodeToByteArray()
        val labeledInfo = ByteArray(2 + HPKE_V1.size + suiteId.size + labelBytes.size + info.size)
        var pos = 0
        labeledInfo[pos++] = ((len ushr 8) and 0xFF).toByte()
        labeledInfo[pos++] = (len and 0xFF).toByte()
        HPKE_V1.copyInto(labeledInfo, pos); pos += HPKE_V1.size
        suiteId.copyInto(labeledInfo, pos); pos += suiteId.size
        labelBytes.copyInto(labeledInfo, pos); pos += labelBytes.size
        info.copyInto(labeledInfo, pos)

        val out = ByteArray(len)
        var t = ByteArray(0)
        var copied = 0
        var counter = 1
        while (copied < len) {
            val block = ByteArray(t.size + labeledInfo.size + 1)
            t.copyInto(block, 0)
            labeledInfo.copyInto(block, t.size)
            block[block.size - 1] = counter.toByte()
            t = hmacSha256(prk, block)
            val take = minOf(t.size, len - copied)
            t.copyInto(out, copied, 0, take)
            copied += take
            counter++
        }
        return out
    }

    fun deriveKeyPair(ikm: ByteArray): Pair<ByteArray, ByteArray> {
        val dkpPrk = labeledExtract(ByteArray(0), SUITE_ID_KEM, "dkp_prk", ikm)
        val sk = labeledExpand(dkpPrk, SUITE_ID_KEM, "sk", ByteArray(0), 32)
        dkpPrk.fill(0)
        val pk = X25519.publicKey(sk)
        return sk to pk
    }

    private fun extractAndExpand(dh: ByteArray, kemContext: ByteArray): ByteArray {
        val eaePrk = labeledExtract(ByteArray(0), SUITE_ID_KEM, "eae_prk", dh)
        try {
            return labeledExpand(eaePrk, SUITE_ID_KEM, "shared_secret", kemContext, NSECRET)
        } finally {
            eaePrk.fill(0)
        }
    }

    private fun keyScheduleBase(sharedSecret: ByteArray, info: ByteArray): Pair<ByteArray, ByteArray> {
        val pskIdHash = labeledExtract(ByteArray(0), SUITE_ID_HPKE, "psk_id_hash", ByteArray(0))
        val infoHash = labeledExtract(ByteArray(0), SUITE_ID_HPKE, "info_hash", info)
        val ksContext = ByteArray(1 + 32 + 32)
        ksContext[0] = MODE_BASE
        pskIdHash.copyInto(ksContext, 1)
        infoHash.copyInto(ksContext, 33)

        val secret = labeledExtract(sharedSecret, SUITE_ID_HPKE, "secret", ByteArray(0))
        try {
            val key = labeledExpand(secret, SUITE_ID_HPKE, "key", ksContext, NK)
            val nonce = labeledExpand(secret, SUITE_ID_HPKE, "base_nonce", ksContext, NN)
            return key to nonce
        } finally {
            secret.fill(0)
        }
    }

    fun sealBaseWithEphemeral(
        pkR: ByteArray,
        skE: ByteArray,
        info: ByteArray,
        aad: ByteArray,
        plaintext: ByteArray,
    ): Pair<ByteArray, ByteArray> {
        val enc = X25519.publicKey(skE)
        val dh = X25519.scalarMult(skE, pkR)
        require(dh.any { it != 0.toByte() }) { "X25519 low-order public key rejected" }
        val kemContext = ByteArray(64)
        enc.copyInto(kemContext, 0)
        pkR.copyInto(kemContext, 32)
        val shared = extractAndExpand(dh, kemContext)
        dh.fill(0)
        val (key, nonce) = keyScheduleBase(shared, info)
        shared.fill(0)
        try {
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce))
            cipher.updateAAD(aad)
            val ct = cipher.doFinal(plaintext)
            return enc to ct
        } finally {
            key.fill(0)
            nonce.fill(0)
        }
    }

    fun sealBase(pkR: ByteArray, info: ByteArray, aad: ByteArray, plaintext: ByteArray): Pair<ByteArray, ByteArray> {
        val skE = ByteArray(32)
        rng.nextBytes(skE)
        try {
            return sealBaseWithEphemeral(pkR, skE, info, aad, plaintext)
        } finally {
            skE.fill(0)
        }
    }

    fun openBase(
        skR: ByteArray,
        enc: ByteArray,
        info: ByteArray,
        aad: ByteArray,
        ciphertext: ByteArray,
    ): ByteArray {
        val pkR = X25519.publicKey(skR)
        val dh = X25519.scalarMult(skR, enc)
        require(dh.any { it != 0.toByte() }) { "X25519 low-order public key rejected" }
        val kemContext = ByteArray(64)
        enc.copyInto(kemContext, 0)
        pkR.copyInto(kemContext, 32)
        val shared = extractAndExpand(dh, kemContext)
        dh.fill(0)
        val (key, nonce) = keyScheduleBase(shared, info)
        shared.fill(0)
        try {
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce))
            cipher.updateAAD(aad)
            return cipher.doFinal(ciphertext)
        } finally {
            key.fill(0)
            nonce.fill(0)
        }
    }

    internal fun sha256(data: ByteArray): ByteArray = MessageDigest.getInstance("SHA-256").digest(data)
}
