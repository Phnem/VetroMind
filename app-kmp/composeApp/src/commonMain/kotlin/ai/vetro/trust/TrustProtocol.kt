package ai.vetro.trust

import java.security.PrivateKey
import java.security.PublicKey
import java.security.Signature
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

object TrustProtocol {
    const val VERSION = 1L
    const val DOMAIN = "vetro.trust.v1"
    const val OP_SECRET_STORE = "secret_store"
    const val OP_HITL_APPROVE = "hitl_approve"
    val HPKE_INFO_SECRET_STORE: ByteArray = "vetro.trust.secret_store.v1".encodeToByteArray()

    @Serializable
    data class HitlOperationPayload(
        @SerialName("policy_version") val policyVersion: Int = 1,
        @SerialName("tool_id") val toolId: String,
        val action: String,
        val argv: List<String> = emptyList(),
        val cwd: String = "",
        @SerialName("target_path") val targetPath: String = "",
        val destination: String = "",
        @SerialName("params_canonical") val paramsCanonical: String = "{}",
        @SerialName("content_sha256") val contentSha256: String = "",
        @SerialName("file_snapshot_sha256") val fileSnapshotSha256: String = "",
        @SerialName("amount_display") val amountDisplay: String = "",
        @SerialName("secret_names") val secretNames: List<String> = emptyList(),
    ) {
        fun toCbor(): CborValue.Map = CborValue.mapFromText(
            listOf(
                "action" to CborValue.Text(action),
                "amount_display" to CborValue.Text(amountDisplay),
                "argv" to CborValue.Array(argv.map { CborValue.Text(it) }),
                "content_sha256" to CborValue.Text(contentSha256),
                "cwd" to CborValue.Text(cwd),
                "destination" to CborValue.Text(destination),
                "file_snapshot_sha256" to CborValue.Text(fileSnapshotSha256),
                "params_canonical" to CborValue.Text(paramsCanonical),
                "policy_version" to CborValue.UInt(policyVersion.toLong()),
                "secret_names" to CborValue.Array(secretNames.map { CborValue.Text(it) }),
                "target_path" to CborValue.Text(targetPath),
                "tool_id" to CborValue.Text(toolId),
            )
        )

        fun payloadHash(): ByteArray = HpkeRfc9180.sha256(DeterministicCbor.encode(toCbor()))

        /**
         * Renders the exact signed fields for the phone approval sheet with all control
         * characters escaped and zero silent truncation.
         */
        fun formatForApprovalDisplay(): List<Pair<String, String>> = buildList {
            add("Инструмент" to escapeControlChars(toolId))
            add("Действие" to escapeControlChars(action))
            if (argv.isNotEmpty()) add("Команда (argv)" to argv.joinToString(" ") { escapeControlChars(it) })
            if (cwd.isNotEmpty()) add("Рабочая папка" to escapeControlChars(cwd))
            if (targetPath.isNotEmpty()) add("Путь" to escapeControlChars(targetPath))
            if (destination.isNotEmpty()) add("Получатель" to escapeControlChars(destination))
            if (amountDisplay.isNotEmpty()) add("Сумма" to escapeControlChars(amountDisplay))
            if (secretNames.isNotEmpty()) add("Секреты" to secretNames.joinToString(", ") { escapeControlChars(it) })
            if (paramsCanonical.isNotEmpty() && paramsCanonical != "{}") {
                add("Параметры" to escapeControlChars(paramsCanonical))
            }
            if (contentSha256.isNotEmpty()) add("SHA-256 содержимого" to escapeControlChars(contentSha256))
            if (fileSnapshotSha256.isNotEmpty()) add("SHA-256 снимка" to escapeControlChars(fileSnapshotSha256))
            add("Версия политики" to policyVersion.toString())
        }
    }

    data class UnsignedEnvelope(
        val version: Long = VERSION,
        val domain: String = DOMAIN,
        val hostId: String,
        val deviceId: String,
        val keyId: String,
        val projectId: String,
        val opType: String,
        val requestId: String,
        val payloadHash: ByteArray,
        val nonce: ByteArray,
        val issuedAt: Long,
        val expiresAt: Long,
    ) {
        fun encodeUnsigned(): ByteArray = DeterministicCbor.encode(
            CborValue.mapFromText(
                listOf(
                    "device_id" to CborValue.Text(deviceId),
                    "domain" to CborValue.Text(domain),
                    "expires_at" to CborValue.UInt(expiresAt),
                    "host_id" to CborValue.Text(hostId),
                    "issued_at" to CborValue.UInt(issuedAt),
                    "key_id" to CborValue.Text(keyId),
                    "nonce" to CborValue.Bytes(nonce),
                    "op_type" to CborValue.Text(opType),
                    "payload_hash" to CborValue.Bytes(payloadHash),
                    "project_id" to CborValue.Text(projectId),
                    "request_id" to CborValue.Text(requestId),
                    "v" to CborValue.UInt(version),
                )
            )
        )

        fun encodeSigned(signatureDer: ByteArray): ByteArray = DeterministicCbor.encode(
            CborValue.mapFromText(
                listOf(
                    "device_id" to CborValue.Text(deviceId),
                    "domain" to CborValue.Text(domain),
                    "expires_at" to CborValue.UInt(expiresAt),
                    "host_id" to CborValue.Text(hostId),
                    "issued_at" to CborValue.UInt(issuedAt),
                    "key_id" to CborValue.Text(keyId),
                    "nonce" to CborValue.Bytes(nonce),
                    "op_type" to CborValue.Text(opType),
                    "payload_hash" to CborValue.Bytes(payloadHash),
                    "project_id" to CborValue.Text(projectId),
                    "request_id" to CborValue.Text(requestId),
                    "signature" to CborValue.Bytes(signatureDer),
                    "v" to CborValue.UInt(version),
                )
            )
        )

        fun signWith(privateKey: PrivateKey): ByteArray {
            val sig = Signature.getInstance("SHA256withECDSA")
            sig.initSign(privateKey)
            sig.update(encodeUnsigned())
            return encodeSigned(sig.sign())
        }

        /** Uses a biometric-unlocked `Signature` (e.g. from Android `BiometricPrompt.CryptoObject`). */
        fun signWithUnlocked(signature: Signature): ByteArray {
            signature.update(encodeUnsigned())
            return encodeSigned(signature.sign())
        }
    }

    fun secretStorePayloadHash(
        varName: String,
        kemId: Int = HpkeRfc9180.KEM_ID_X25519_SHA256,
        kdfId: Int = HpkeRfc9180.KDF_ID_HKDF_SHA256,
        aeadId: Int = HpkeRfc9180.AEAD_ID_AES_256_GCM,
        enc: ByteArray,
        ciphertext: ByteArray,
    ): ByteArray {
        val cbor = CborValue.mapFromText(
            listOf(
                "aead_id" to CborValue.UInt(aeadId.toLong()),
                "ciphertext_sha256" to CborValue.Bytes(HpkeRfc9180.sha256(ciphertext)),
                "enc" to CborValue.Bytes(enc),
                "kdf_id" to CborValue.UInt(kdfId.toLong()),
                "kem_id" to CborValue.UInt(kemId.toLong()),
                "var_name" to CborValue.Text(varName),
            )
        )
        return HpkeRfc9180.sha256(DeterministicCbor.encode(cbor))
    }

    fun secretStoreAad(
        hostId: String,
        deviceId: String,
        projectId: String,
        requestId: String,
        expiresAt: Long,
    ): ByteArray = DeterministicCbor.encode(
        CborValue.mapFromText(
            listOf(
                "device_id" to CborValue.Text(deviceId),
                "domain" to CborValue.Text(DOMAIN),
                "expires_at" to CborValue.UInt(expiresAt),
                "host_id" to CborValue.Text(hostId),
                "op_type" to CborValue.Text(OP_SECRET_STORE),
                "project_id" to CborValue.Text(projectId),
                "request_id" to CborValue.Text(requestId),
                "v" to CborValue.UInt(VERSION),
            )
        )
    )

    fun verifyP256(unsignedCbor: ByteArray, signatureDer: ByteArray, publicKey: PublicKey): Boolean {
        val sig = Signature.getInstance("SHA256withECDSA")
        sig.initVerify(publicKey)
        sig.update(unsignedCbor)
        return sig.verify(signatureDer)
    }

    fun escapeControlChars(raw: String): String = buildString(raw.length) {
        for (ch in raw) {
            if (ch.code < 0x20 || ch.code == 0x7F || ch == '\u202E' || ch == '\u202D' || ch == '\u200E' || ch == '\u200F') {
                append("\\u").append(ch.code.toString(16).padStart(4, '0'))
            } else {
                append(ch)
            }
        }
    }
}
