package ai.vetro.trust

data class EnrolledTrustDevice(
    val deviceId: String,
    val keyId: String,
    val alias: String,
)

data class EnrolledHardwareKey(
    val identity: EnrolledTrustDevice,
    val publicKeySpkiDer: ByteArray,
    val certificateChainDer: List<ByteArray>,
    val attestationLevel: String,
)

/**
 * Cross-platform bridge connecting Compose UI (`DecisionCards.kt`) to hardware signing
 * (`AndroidTrustKeystore` + `BiometricPrompt.CryptoObject`) and `FLAG_SECURE`.
 */
expect object TrustPlatformBridge {
    val supportsHardwareBiometricSigning: Boolean
    fun setScreenSecure(secure: Boolean)
    fun enrolledDevice(): EnrolledTrustDevice?
    fun enrollHardwareKey(attestationChallenge: ByteArray): Result<EnrolledHardwareKey>
    suspend fun signEnvelopeWithBiometric(
        title: String,
        subtitle: String,
        envelope: TrustProtocol.UnsignedEnvelope,
    ): Result<ByteArray>
}
