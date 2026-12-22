package ai.vetro.trust

import ai.vetro.AndroidPlatformHolder

actual object TrustPlatformBridge {
    actual val supportsHardwareBiometricSigning: Boolean = true

    actual fun setScreenSecure(secure: Boolean) {
        val activity = AndroidPlatformHolder.currentActivity?.get() ?: return
        AndroidTrustKeystore.setFlagSecure(activity, secure)
    }

    actual fun enrolledDevice(): EnrolledTrustDevice? {
        val ctx = AndroidPlatformHolder.appContext?.get() ?: return null
        return AndroidTrustKeystore.loadEnrolledIdentity(ctx)
    }

    actual fun enrollHardwareKey(attestationChallenge: ByteArray): Result<EnrolledHardwareKey> = runCatching {
        val ctx = AndroidPlatformHolder.appContext?.get()
            ?: error("Контекст Android недоступен")
        val identity = AndroidTrustKeystore.newDeviceIdentity()
        val report = AndroidTrustKeystore.ensureHardwareSigningKey(identity.alias, attestationChallenge)
        AndroidTrustKeystore.saveEnrolledIdentity(ctx, identity)
        EnrolledHardwareKey(
            identity = identity,
            publicKeySpkiDer = report.publicKeySpkiDer,
            certificateChainDer = report.certificateChainDer,
            attestationLevel = report.attestationLevel,
        )
    }

    actual suspend fun signEnvelopeWithBiometric(
        title: String,
        subtitle: String,
        envelope: TrustProtocol.UnsignedEnvelope,
    ): Result<ByteArray> {
        val activity = AndroidPlatformHolder.currentActivity?.get()
            ?: return Result.failure(IllegalStateException("Окно Android недоступно для биометрии"))
        val enrolled = enrolledDevice()
            ?: return Result.failure(IllegalStateException("Телефон не привязан к защищённому режиму"))
        return AndroidTrustKeystore.signWithBiometricPrompt(
            activity = activity,
            alias = enrolled.alias,
            title = title,
            subtitle = subtitle,
            envelope = envelope,
        )
    }
}
