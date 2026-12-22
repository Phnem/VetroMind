package ai.vetro.trust

import io.ktor.client.HttpClient
import io.ktor.client.engine.cio.CIO
import io.ktor.client.request.delete
import io.ktor.client.request.get
import io.ktor.client.request.post
import io.ktor.client.request.setBody
import io.ktor.client.statement.bodyAsText
import io.ktor.http.ContentType
import io.ktor.http.contentType
import java.io.File
import java.net.ServerSocket
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.Base64
import kotlin.io.path.createTempDirectory
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertTrue
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

class TrustProtocolTest {

    private fun hexToBytes(hex: String): ByteArray =
        ByteArray(hex.length / 2) { i -> hex.substring(i * 2, i * 2 + 2).toInt(16).toByte() }

    private fun bytesToHex(bytes: ByteArray): String =
        bytes.joinToString("") { "%02x".format(it.toInt() and 0xFF) }

    // Minimal DER X.509 v3 builder for synthetic Android Key Attestation chains in interop tests.
    private fun derWrap(tag: Int, body: ByteArray): ByteArray {
        val lenBytes = when {
            body.size < 0x80 -> byteArrayOf(body.size.toByte())
            body.size <= 0xFF -> byteArrayOf(0x81.toByte(), body.size.toByte())
            else -> byteArrayOf(0x82.toByte(), (body.size ushr 8).toByte(), (body.size and 0xFF).toByte())
        }
        return byteArrayOf(tag.toByte()) + lenBytes + body
    }

    private fun derOid(bytes: ByteArray) = derWrap(0x06, bytes)
    private fun derBitString(bytes: ByteArray) = derWrap(0x03, byteArrayOf(0) + bytes)
    private fun derCn(name: String) = derWrap(0x30, derWrap(0x31, derWrap(0x30, derOid(byteArrayOf(0x55, 0x04, 0x03)) + derWrap(0x0C, name.encodeToByteArray()))))
    private fun derValidity() = derWrap(0x30, derWrap(0x17, "260101000000Z".encodeToByteArray()) + derWrap(0x17, "350101000000Z".encodeToByteArray()))
    private fun derEcdsaSha256() = derWrap(0x30, derOid(byteArrayOf(0x2A, 0x86.toByte(), 0x48, 0xCE.toByte(), 0x3D, 0x04, 0x03, 0x02)))

    /** basicConstraints CA=true and keyUsage keyCertSign, as a real attestation root declares. */
    private fun caExtensions() =
        derWrap(0x30, derOid(byteArrayOf(0x55, 0x1D, 0x13)) + derWrap(0x04, derWrap(0x30, derWrap(0x01, byteArrayOf(0xFF.toByte()))))) +
            derWrap(0x30, derOid(byteArrayOf(0x55, 0x1D, 0x0F)) + derWrap(0x04, derWrap(0x03, byteArrayOf(0x02, 0x04))))

    private fun derWrapTag(tagBytes: ByteArray, body: ByteArray): ByteArray {
        val lenBytes = when {
            body.size < 0x80 -> byteArrayOf(body.size.toByte())
            body.size <= 0xFF -> byteArrayOf(0x81.toByte(), body.size.toByte())
            else -> byteArrayOf(0x82.toByte(), (body.size ushr 8).toByte(), (body.size and 0xFF).toByte())
        }
        return tagBytes + lenBytes + body
    }

    private fun buildAttestationExt(
        secLevel: Int,
        challenge: ByteArray,
        packageName: String = "ai.vetro.mind",
        deviceLocked: Boolean = true,
        verifiedBootState: Int = 0,
    ): ByteArray {
        val oidAndroid = byteArrayOf(0x2B, 0x06, 0x01, 0x04, 0x01, 0xD6.toByte(), 0x79, 0x02, 0x01, 0x11)
        // softwareEnforced: [709] (0xBF 0x85 0x45) -> OCTET STRING -> AttestationApplicationId
        val pkgInfo = derWrap(0x30, derWrap(0x04, packageName.encodeToByteArray()) + derWrap(0x02, byteArrayOf(9)))
        val appIdSeq = derWrap(0x30, derWrap(0x31, pkgInfo) + derWrap(0x31, derWrap(0x04, ByteArray(32) { 0xAB.toByte() })))
        val swEnforced = derWrap(0x30, derWrapTag(byteArrayOf(0xBF.toByte(), 0x85.toByte(), 0x45), derWrap(0x04, appIdSeq)))
        // teeEnforced: [704] (0xBF 0x85 0x40) -> RootOfTrust SEQUENCE
        val rot = derWrap(
            0x30,
            derWrap(0x04, ByteArray(32) { 0x11 }) +
                derWrap(0x01, byteArrayOf(if (deviceLocked) 0xFF.toByte() else 0x00)) +
                derWrap(0x0A, byteArrayOf(verifiedBootState.toByte())),
        )
        val teeEnforced = derWrap(0x30, derWrapTag(byteArrayOf(0xBF.toByte(), 0x85.toByte(), 0x40), rot))
        val keyDesc = derWrap(
            0x30,
            derWrap(0x02, byteArrayOf(4)) +
                derWrap(0x0A, byteArrayOf(secLevel.toByte())) +
                derWrap(0x02, byteArrayOf(41)) +
                derWrap(0x0A, byteArrayOf(secLevel.toByte())) +
                derWrap(0x04, challenge) +
                derWrap(0x04, ByteArray(0)) +
                swEnforced +
                teeEnforced,
        )
        return derWrap(0x30, derOid(oidAndroid) + derWrap(0x04, keyDesc))
    }

    private fun buildCert(subject: String, issuer: String, subjectSpki: ByteArray, issuerKp: KeyPair, ext: ByteArray?): ByteArray {
        var tbsBody = derWrap(0xA0, derWrap(0x02, byteArrayOf(2))) +
            derWrap(0x02, byteArrayOf(1)) +
            derEcdsaSha256() +
            derCn(issuer) +
            derValidity() +
            derCn(subject) +
            subjectSpki
        if (ext != null) tbsBody += derWrap(0xA3, derWrap(0x30, ext))
        val tbsDer = derWrap(0x30, tbsBody)
        val sig = Signature.getInstance("SHA256withECDSA").apply {
            initSign(issuerKp.private)
            update(tbsDer)
        }.sign()
        return derWrap(0x30, tbsDer + derEcdsaSha256() + derBitString(sig))
    }

    @Test
    fun deterministicCborAndPayloadHashMatchRustVectorsByteForByte() {
        val op = TrustProtocol.HitlOperationPayload(
            policyVersion = 1,
            toolId = "run_command",
            action = "exec",
            argv = listOf("git", "push", "origin", "main"),
            cwd = "/workspace/app",
            targetPath = "",
            destination = "github.com",
            paramsCanonical = "{}",
            contentSha256 = "",
            fileSnapshotSha256 = "",
            amountDisplay = "",
            secretNames = listOf("GITHUB_TOKEN"),
        )
        val payloadHash = op.payloadHash()
        assertEquals(
            "49bc9991ad349121cb04a64db0bca5bc532a9b39323a8a78b476d16e48ddcd6b",
            bytesToHex(payloadHash),
        )

        val env = TrustProtocol.UnsignedEnvelope(
            version = 1,
            domain = TrustProtocol.DOMAIN,
            hostId = "vetro-host-test",
            deviceId = "phone-1",
            keyId = "key-1",
            projectId = "proj-1",
            opType = TrustProtocol.OP_HITL_APPROVE,
            requestId = "req-1",
            payloadHash = payloadHash,
            nonce = ByteArray(16) { 0x11 },
            issuedAt = 1_800_000_000_000L,
            expiresAt = 1_800_000_060_000L,
        )
        val unsignedSha = bytesToHex(HpkeRfc9180.sha256(env.encodeUnsigned()))
        assertEquals(
            "60fc94992fb2ddf8938fdb07d3fbd4cec3292b87bc941a22dafa52af50c439c5",
            unsignedSha,
        )

        assertFailsWith<IllegalArgumentException> { DeterministicCbor.decodeStrict(byteArrayOf(0x18, 0x05)) }
        assertFailsWith<IllegalArgumentException> {
            DeterministicCbor.decodeStrict(byteArrayOf(0xA2.toByte(), 0x61, 'a'.code.toByte(), 0x01, 0x61, 'a'.code.toByte(), 0x02))
        }
    }

    @Test
    fun rfc9180HpkeVectorsMatchRustAndRejectTamperedAad() {
        val ikmE = hexToBytes("7268600d403fce431561aef583ee1613527cff655c1343f29812e66706df3234")
        val (skE, pkE) = HpkeRfc9180.deriveKeyPair(ikmE)
        assertEquals("52c4a758a802cd8b936eceea314432798d5baf2d7e9235dc084ab1b9cfa2f736", bytesToHex(skE))
        assertEquals("37fda3567bdbd628e88668c3c8d7e97d1d1253b6d4ea6d44c150f741f1bf4431", bytesToHex(pkE))

        val ikmR = hexToBytes("6db9df30aa07dd42ee5e8181afdb977e538f5e1fec8a06223f33f7013e525037")
        val (skR, pkR) = HpkeRfc9180.deriveKeyPair(ikmR)
        assertEquals("4612c550263fc8ad58375df3f557aac531d26850903e55a9f23f21d8534e8ac8", bytesToHex(skR))
        assertEquals("3948cfe0ad1ddb695d780e59077195da6c56506b027329794ab02bca80815c4d", bytesToHex(pkR))

        val info = "vetro.trust.secret_store.v1".encodeToByteArray()
        val aad = "host-1|dev-1|proj-1|req-1|1800000060000".encodeToByteArray()
        val pt = """{"var_name":"OPENAI_API_KEY","secret_value":"sk-test-1234567890","project_id":"proj-1"}""".encodeToByteArray()
        val (enc, ct) = HpkeRfc9180.sealBaseWithEphemeral(pkR, skE, info, aad, pt)
        assertContentEquals(pkE, enc)
        assertContentEquals(pt, HpkeRfc9180.openBase(skR, enc, info, aad, ct))
        assertFailsWith<Exception> { HpkeRfc9180.openBase(skR, enc, info, "wrong-aad".encodeToByteArray(), ct) }
    }

    @Test
    fun editorSanitizerMasksSecretsClearsBuffersAndExpiresExclusionsOnEdit() {
        val editor = SecretEditorState()
        val beacon = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz"
        editor.onTextChanged("Use token $beacon please")
        assertTrue(editor.hasUnresolvedSecrets)
        assertTrue(editor.flagSecureRequired)
        assertFalse(editor.prewarmAllowed)
        assertEquals("ANTHROPIC_API_KEY", editor.spans[0].varName)
        assertFalse(editor.sanitizedText().value.contains(beacon))

        editor.renameSecret(0, "CLAUDE_PROD_KEY")
        assertTrue(editor.sanitizedText().value.contains("{{SECRET:CLAUDE_PROD_KEY}}"))

        editor.markNotASecret(0)
        assertFalse(editor.hasUnresolvedSecrets)
        assertTrue(editor.prewarmAllowed)

        editor.onTextChanged("Use token $beacon please!")
        assertTrue(editor.hasUnresolvedSecrets)
        assertFalse(editor.sanitizedText().value.contains(beacon))

        editor.clearAll()
        assertFalse(editor.flagSecureRequired)

        val op = TrustProtocol.HitlOperationPayload(toolId = "run_command", action = "exec", argv = listOf("echo", "hi\u202Eevil"))
        assertTrue(op.formatForApprovalDisplay().toMap()["Команда (argv)"]!!.contains("\\u202e"))
    }

    @Test
    fun kotlinAttestedEnrollmentHpkeAndSignedCborInteropWithRealRustHostd() = runBlocking {
        val dir = createTempDirectory("vetro-stage8-interop").toFile()
        val port = ServerSocket(0).use { it.localPort }
        val binary = File(checkNotNull(System.getProperty("vetro.test.host")))
        val kpg = KeyPairGenerator.getInstance("EC").apply { initialize(ECGenParameterSpec("secp256r1")) }
        val rootKp = kpg.generateKeyPair()
        val rootSpkiSha = bytesToHex(HpkeRfc9180.sha256(rootKp.public.encoded))

        val process = ProcessBuilder(
            binary.absolutePath, "--port", port.toString(), "--data-dir", dir.absolutePath,
        ).apply {
            environment()["VETRO_SECRET_BACKEND"] = "memory"
            environment()["VETRO_TRUST_TEST_ROOT_SHA256"] = rootSpkiSha
            redirectOutput(ProcessBuilder.Redirect.DISCARD)
            redirectError(ProcessBuilder.Redirect.DISCARD)
        }.start()

        val http = HttpClient(CIO)
        val b64 = Base64.getEncoder()
        val b64Dec = Base64.getDecoder()
        val base = "http://127.0.0.1:$port"
        try {
            withTimeout(45_000) {
                while (process.isAlive && runCatching { http.get("$base/api/v1/health").status.value == 200 }.getOrDefault(false).not()) {
                    delay(150)
                }
                val statusJson = Json.parseToJsonElement(http.get("$base/api/v1/trust/status").bodyAsText()).jsonObject
                val hostId = statusJson["host_id"]!!.jsonPrimitive.content
                val hostX25519Pk = b64Dec.decode(statusJson["host_x25519_public_b64"]!!.jsonPrimitive.content)

                // 0) Enrollment WITHOUT host-issued single-use enrollment_code MUST be rejected (403)!
                val attChNoCode = Json.parseToJsonElement(http.post("$base/api/v1/trust/attestation-challenge").bodyAsText()).jsonObject
                val kpNoCode = kpg.generateKeyPair()
                val noCodeChain = listOf(
                    buildCert("Leaf", "Root", kpNoCode.public.encoded, rootKp, buildAttestationExt(2, b64Dec.decode(attChNoCode["challenge_b64"]!!.jsonPrimitive.content))),
                    buildCert("Root", "Root", rootKp.public.encoded, rootKp, caExtensions()),
                )
                val noCodeResp = http.post("$base/api/v1/trust/devices") {
                    contentType(ContentType.Application.Json)
                    setBody(
                        """{"device_id":"open-phone","key_id":"k-open","device_name":"Open","p256_public_key_b64":"${b64.encodeToString(kpNoCode.public.encoded)}","attestation_challenge_id":"${attChNoCode["challenge_id"]!!.jsonPrimitive.content}","attestation_chain_b64":["${b64.encodeToString(noCodeChain[0])}","${b64.encodeToString(noCodeChain[1])}"]}"""
                    )
                }
                assertEquals(403, noCodeResp.status.value, "first enrollment without enrollment_code must fail")

                // 1) Software-attested key (SecurityLevel=0) MUST be rejected even WITH an enrollment code!
                val codeSoft = Json.parseToJsonElement(http.post("$base/api/v1/trust/enrollment-code").bodyAsText()).jsonObject["code"]!!.jsonPrimitive.content
                val attChSoft = Json.parseToJsonElement(http.post("$base/api/v1/trust/attestation-challenge").bodyAsText()).jsonObject
                val softKp = kpg.generateKeyPair()
                val softChain = listOf(
                    buildCert("Leaf", "Root", softKp.public.encoded, rootKp, buildAttestationExt(0, b64Dec.decode(attChSoft["challenge_b64"]!!.jsonPrimitive.content))),
                    buildCert("Root", "Root", rootKp.public.encoded, rootKp, caExtensions()),
                )
                val softResp = http.post("$base/api/v1/trust/devices") {
                    contentType(ContentType.Application.Json)
                    setBody(
                        """{"device_id":"soft-phone","key_id":"k-soft","device_name":"Soft","p256_public_key_b64":"${b64.encodeToString(softKp.public.encoded)}","attestation_challenge_id":"${attChSoft["challenge_id"]!!.jsonPrimitive.content}","attestation_chain_b64":["${b64.encodeToString(softChain[0])}","${b64.encodeToString(softChain[1])}"],"enrollment_code":"$codeSoft"}"""
                    )
                }
                assertEquals(403, softResp.status.value, softResp.bodyAsText())

                // 2) StrongBox-attested key (SecurityLevel=2) with valid host enrollment_code enrolls cleanly!
                val codeOk = Json.parseToJsonElement(http.post("$base/api/v1/trust/enrollment-code").bodyAsText()).jsonObject["code"]!!.jsonPrimitive.content
                val attCh = Json.parseToJsonElement(http.post("$base/api/v1/trust/attestation-challenge").bodyAsText()).jsonObject
                val kp = kpg.generateKeyPair()
                val sbChain = listOf(
                    buildCert("Leaf", "Root", kp.public.encoded, rootKp, buildAttestationExt(2, b64Dec.decode(attCh["challenge_b64"]!!.jsonPrimitive.content))),
                    buildCert("Root", "Root", rootKp.public.encoded, rootKp, caExtensions()),
                )
                val regResp = http.post("$base/api/v1/trust/devices") {
                    contentType(ContentType.Application.Json)
                    setBody(
                        """{"device_id":"pixel-interop","key_id":"k-interop-1","device_name":"Pixel Interop","p256_public_key_b64":"${b64.encodeToString(kp.public.encoded)}","attestation_challenge_id":"${attCh["challenge_id"]!!.jsonPrimitive.content}","attestation_chain_b64":["${b64.encodeToString(sbChain[0])}","${b64.encodeToString(sbChain[1])}"],"enrollment_code":"$codeOk"}"""
                    )
                }
                assertEquals(200, regResp.status.value, regResp.bodyAsText())
                assertTrue("\"strongbox\"" in regResp.bodyAsText())

                // 3) End-to-end Kotlin HPKE RFC 9180 + Kotlin P-256 CBOR -> Rust secret_store
                val chResp = http.post("$base/api/v1/trust/challenges") {
                    contentType(ContentType.Application.Json)
                    setBody("""{"project_id":"proj-interop","op_type":"secret_store","ttl_ms":60000}""")
                }
                val ch = Json.parseToJsonElement(chResp.bodyAsText()).jsonObject
                val reqId = ch["request_id"]!!.jsonPrimitive.content
                val nonce = b64Dec.decode(ch["nonce_b64"]!!.jsonPrimitive.content)
                val issuedAt = ch["issued_at_ms"]!!.jsonPrimitive.content.toLong()
                val expiresAt = ch["expires_at_ms"]!!.jsonPrimitive.content.toLong()

                val beacon = "sk-kotlin-rust-interop-9988776655443322"
                val aad = TrustProtocol.secretStoreAad(hostId, "pixel-interop", "proj-interop", reqId, expiresAt)
                val pt = """{"var_name":"OPENAI_API_KEY","secret_value":"$beacon","project_id":"proj-interop"}""".encodeToByteArray()
                val (enc, ct) = HpkeRfc9180.sealBase(hostX25519Pk, TrustProtocol.HPKE_INFO_SECRET_STORE, aad, pt)
                val payloadHash = TrustProtocol.secretStorePayloadHash("OPENAI_API_KEY", enc = enc, ciphertext = ct)
                val signedCbor = TrustProtocol.UnsignedEnvelope(
                    hostId = hostId,
                    deviceId = "pixel-interop",
                    keyId = "k-interop-1",
                    projectId = "proj-interop",
                    opType = TrustProtocol.OP_SECRET_STORE,
                    requestId = reqId,
                    payloadHash = payloadHash,
                    nonce = nonce,
                    issuedAt = issuedAt,
                    expiresAt = expiresAt,
                ).signWith(kp.private)

                val storeResp = http.post("$base/api/v1/trust/secret-store") {
                    contentType(ContentType.Application.Json)
                    setBody(
                        """{"signed_envelope_b64":"${b64.encodeToString(signedCbor)}","var_name":"OPENAI_API_KEY","enc_b64":"${b64.encodeToString(enc)}","ciphertext_b64":"${b64.encodeToString(ct)}"}"""
                    )
                }
                assertEquals(200, storeResp.status.value, storeResp.bodyAsText())
                assertFalse(beacon in storeResp.bodyAsText())

                // 4) Unconfirmed DELETE is rejected (403); confirmed local-host revoke locks into recovery_required!
                assertEquals(403, http.delete("$base/api/v1/trust/devices/pixel-interop").status.value)
                val revResp = http.delete("$base/api/v1/trust/devices/pixel-interop?confirm_local_host=true")
                assertEquals(200, revResp.status.value, revResp.bodyAsText())
                val revJson = Json.parseToJsonElement(revResp.bodyAsText()).jsonObject
                assertEquals(true, revJson["protected_mode"]!!.jsonPrimitive.content.toBoolean())
                assertEquals(true, revJson["recovery_required"]!!.jsonPrimitive.content.toBoolean())

                // Revoked device_id CANNOT be resurrected even with a fresh enrollment code!
                val codeRes = Json.parseToJsonElement(http.post("$base/api/v1/trust/enrollment-code").bodyAsText()).jsonObject["code"]!!.jsonPrimitive.content
                val attChRes = Json.parseToJsonElement(http.post("$base/api/v1/trust/attestation-challenge").bodyAsText()).jsonObject
                val resChain = listOf(
                    buildCert("Leaf", "Root", kp.public.encoded, rootKp, buildAttestationExt(2, b64Dec.decode(attChRes["challenge_b64"]!!.jsonPrimitive.content))),
                    buildCert("Root", "Root", rootKp.public.encoded, rootKp, caExtensions()),
                )
                val resResp = http.post("$base/api/v1/trust/devices") {
                    contentType(ContentType.Application.Json)
                    setBody(
                        """{"device_id":"pixel-interop","key_id":"k-interop-2","device_name":"Resurrect","p256_public_key_b64":"${b64.encodeToString(kp.public.encoded)}","attestation_challenge_id":"${attChRes["challenge_id"]!!.jsonPrimitive.content}","attestation_chain_b64":["${b64.encodeToString(resChain[0])}","${b64.encodeToString(resChain[1])}"],"enrollment_code":"$codeRes"}"""
                    )
                }
                assertEquals(403, resResp.status.value, "revoked device must NEVER be resurrected")
            }
        } finally {
            http.close()
            process.destroyForcibly().waitFor()
            dir.deleteRecursively()
        }
        Unit
    }
}
