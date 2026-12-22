package ai.vetro.trust

import android.app.Activity
import android.content.Context
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import android.view.WindowManager
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.UUID
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlin.coroutines.resume

data class KeystoreKeyReport(
    val alias: String,
    val publicKeySpkiDer: ByteArray,
    val certificateChainDer: List<ByteArray>,
    val attestationLevel: String, // "strongbox" | "tee" | "software"
    val hardwareBacked: Boolean,
)

/**
 * Android Keystore P-256 signing key & BiometricPrompt manager for Stage 8 protected mode:
 * - Creates a non-exportable EC P-256 key with `setAttestationChallenge(challenge)` requiring
 *   strong biometric authentication on EVERY single signature operation.
 * - Prefers StrongBox; falls back to TEE; refuses software-only keys.
 * - Exports the full DER X.509 attestation certificate chain for host-side verification.
 * - Uses `BiometricPrompt.CryptoObject(signature)` so biometrics unlocks the hardware key itself.
 */
object AndroidTrustKeystore {
    private const val ANDROID_KEYSTORE = "AndroidKeyStore"
    private const val PREFS_NAME = "vetro_trust_device"

    fun setFlagSecure(activity: Activity, secure: Boolean) {
        activity.runOnUiThread {
            if (secure) {
                activity.window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
            } else {
                activity.window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
            }
        }
    }

    fun loadEnrolledIdentity(context: Context): EnrolledTrustDevice? {
        val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        val deviceId = prefs.getString("device_id", null) ?: return null
        val keyId = prefs.getString("key_id", null) ?: return null
        val alias = prefs.getString("alias", null) ?: return null
        val ks = runCatching { KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) } }.getOrNull() ?: return null
        if (!ks.containsAlias(alias)) return null
        return EnrolledTrustDevice(deviceId = deviceId, keyId = keyId, alias = alias)
    }

    fun saveEnrolledIdentity(context: Context, identity: EnrolledTrustDevice) {
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit()
            .putString("device_id", identity.deviceId)
            .putString("key_id", identity.keyId)
            .putString("alias", identity.alias)
            .apply()
    }

    fun clearEnrolledIdentity(context: Context) {
        val prev = loadEnrolledIdentity(context)
        if (prev != null) deleteKey(prev.alias)
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit().clear().apply()
    }

    fun ensureHardwareSigningKey(
        alias: String,
        attestationChallenge: ByteArray,
    ): KeystoreKeyReport {
        require(attestationChallenge.isNotEmpty()) { "Attestation challenge must not be empty" }
        val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        if (ks.containsAlias(alias)) {
            ks.deleteEntry(alias)
        }
        generateKey(alias, attestationChallenge, preferStrongBox = Build.VERSION.SDK_INT >= Build.VERSION_CODES.P)
        val entry = ks.getEntry(alias, null) as? KeyStore.PrivateKeyEntry
            ?: error("Ключ подписи не найден в Android Keystore")
        val (level, hwBacked) = inspectSecurityLevel(entry.privateKey)
        if (!hwBacked) {
            ks.deleteEntry(alias)
            error("Защищённый режим заблокирован: устройство не поддерживает аппаратный Android Keystore (StrongBox/TEE).")
        }
        val chain = ks.getCertificateChain(alias)?.map { it.encoded }
            ?: listOf(entry.certificate.encoded)
        return KeystoreKeyReport(
            alias = alias,
            publicKeySpkiDer = entry.certificate.publicKey.encoded,
            certificateChainDer = chain,
            attestationLevel = level,
            hardwareBacked = true,
        )
    }

    fun prepareBiometricSignature(alias: String): Signature {
        val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val privateKey = ks.getKey(alias, null) as? PrivateKey
            ?: error("Ключ подписи $alias отсутствует в Android Keystore")
        return Signature.getInstance("SHA256withECDSA").apply {
            initSign(privateKey)
        }
    }

    suspend fun signWithBiometricPrompt(
        activity: Activity,
        alias: String,
        title: String,
        subtitle: String,
        envelope: TrustProtocol.UnsignedEnvelope,
    ): Result<ByteArray> {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) {
            return Result.failure(IllegalStateException("Биометрическая подпись требует Android 9+ (API 28+)"))
        }
        val signature = runCatching { prepareBiometricSignature(alias) }.getOrElse { return Result.failure(it) }
        return suspendCancellableCoroutine { cont ->
            val cancelSignal = CancellationSignal()
            cont.invokeOnCancellation { cancelSignal.cancel() }
            activity.runOnUiThread {
                try {
                    val builder = BiometricPrompt.Builder(activity)
                        .setTitle(title)
                        .setSubtitle(subtitle)
                        .setNegativeButton("Отменить", activity.mainExecutor) { _, _ ->
                            if (cont.isActive) {
                                cont.resume(Result.failure(IllegalStateException("Биометрия отменена пользователем")))
                            }
                        }
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                        builder.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
                    }
                    val prompt = builder.build()
                    val cryptoObj = BiometricPrompt.CryptoObject(signature)
                    prompt.authenticate(
                        cryptoObj,
                        cancelSignal,
                        activity.mainExecutor,
                        object : BiometricPrompt.AuthenticationCallback() {
                            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                                val unlocked = result.cryptoObject?.signature
                                val outcome = runCatching {
                                    checkNotNull(unlocked) { "CryptoObject signature missing" }
                                    envelope.signWithUnlocked(unlocked)
                                }
                                if (cont.isActive) cont.resume(outcome)
                            }

                            override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                                if (cont.isActive) {
                                    cont.resume(Result.failure(IllegalStateException("Отказ биометрии: $errString")))
                                }
                            }
                        },
                    )
                } catch (e: Throwable) {
                    if (cont.isActive) cont.resume(Result.failure(e))
                }
            }
        }
    }

    fun newDeviceIdentity(prefix: String = "android"): EnrolledTrustDevice {
        val id = "$prefix-${UUID.randomUUID().toString().take(12)}"
        val keyId = "key-${UUID.randomUUID().toString().take(12)}"
        return EnrolledTrustDevice(deviceId = id, keyId = keyId, alias = "vetro_trust_$keyId")
    }

    fun deleteKey(alias: String) {
        runCatching {
            val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
            if (ks.containsAlias(alias)) ks.deleteEntry(alias)
        }
    }

    private fun generateKey(alias: String, challenge: ByteArray, preferStrongBox: Boolean) {
        val kpg = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, ANDROID_KEYSTORE)
        fun buildSpec(strongBox: Boolean): KeyGenParameterSpec {
            val builder = KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_SIGN)
                .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                .setDigests(KeyProperties.DIGEST_SHA256)
                .setUserAuthenticationRequired(true)
                .setAttestationChallenge(challenge)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                builder.setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG)
            } else {
                @Suppress("DEPRECATION")
                builder.setUserAuthenticationValidityDurationSeconds(-1)
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                builder.setInvalidatedByBiometricEnrollment(true)
            }
            if (strongBox && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                builder.setIsStrongBoxBacked(true)
            }
            return builder.build()
        }
        if (preferStrongBox && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            try {
                kpg.initialize(buildSpec(strongBox = true))
                kpg.generateKeyPair()
                return
            } catch (_: StrongBoxUnavailableException) {
                // Fall back to TEE hardware keystore and verify via KeyInfo below.
            }
        }
        kpg.initialize(buildSpec(strongBox = false))
        kpg.generateKeyPair()
    }

    private fun inspectSecurityLevel(key: PrivateKey): Pair<String, Boolean> {
        val factory = KeyFactory.getInstance(key.algorithm, ANDROID_KEYSTORE)
        val info = factory.getKeySpec(key, KeyInfo::class.java)
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            when (info.securityLevel) {
                KeyProperties.SECURITY_LEVEL_STRONGBOX -> "strongbox" to true
                KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT -> "tee" to true
                else -> "software" to false
            }
        } else {
            @Suppress("DEPRECATION")
            val hw = info.isInsideSecureHardware
            (if (hw) "tee" else "software") to hw
        }
    }
}
