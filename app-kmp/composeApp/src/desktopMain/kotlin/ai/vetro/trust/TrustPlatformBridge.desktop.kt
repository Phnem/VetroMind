package ai.vetro.trust

actual object TrustPlatformBridge {
    actual val supportsHardwareBiometricSigning: Boolean = false

    actual fun setScreenSecure(secure: Boolean) {
        // Desktop OS does not expose Android's WindowManager.FLAG_SECURE.
    }

    actual fun enrolledDevice(): EnrolledTrustDevice? = null

    actual fun enrollHardwareKey(attestationChallenge: ByteArray): Result<EnrolledHardwareKey> =
        Result.failure(IllegalStateException("Аппаратная биометрическая подпись доступна только на привязанном телефоне Android"))

    actual suspend fun signEnvelopeWithBiometric(
        title: String,
        subtitle: String,
        envelope: TrustProtocol.UnsignedEnvelope,
    ): Result<ByteArray> =
        Result.failure(IllegalStateException("Подтвердите операцию биометрией на привязанном телефоне"))
}
