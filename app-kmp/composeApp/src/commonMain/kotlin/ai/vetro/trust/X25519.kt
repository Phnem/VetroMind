package ai.vetro.trust

import java.math.BigInteger

/**
 * Pure RFC 7748 X25519 Montgomery ladder over GF(2^255 - 19).
 * Works uniformly across Desktop JVM 17+ and Android API 26+ (avoiding Android API 33 XDH limits).
 */
internal object X25519 {
    private val P = BigInteger.ONE.shiftLeft(255).subtract(BigInteger.valueOf(19))
    private val A24 = BigInteger.valueOf(121665)
    private val BASE_POINT = ByteArray(32).apply { this[0] = 9 }

    fun publicKey(scalar: ByteArray): ByteArray = scalarMult(scalar, BASE_POINT)

    fun scalarMult(scalar: ByteArray, uBytes: ByteArray): ByteArray {
        require(scalar.size == 32 && uBytes.size == 32) { "X25519 inputs must be 32 bytes" }
        val k = clamp(scalar)
        val u = decodeUCoordinate(uBytes)

        var x2 = BigInteger.ONE
        var z2 = BigInteger.ZERO
        var x3 = u
        var z3 = BigInteger.ONE
        var swap = 0

        for (t in 254 downTo 0) {
            val kt = (k[t / 8].toInt() ushr (t % 8)) and 1
            swap = swap xor kt
            if (swap != 0) {
                val tx = x2; x2 = x3; x3 = tx
                val tz = z2; z2 = z3; z3 = tz
            }
            swap = kt

            val a = x2.add(z2).mod(P)
            val aa = a.multiply(a).mod(P)
            val b = x2.subtract(z2).mod(P)
            val bb = b.multiply(b).mod(P)
            val e = aa.subtract(bb).mod(P)
            val c = x3.add(z3).mod(P)
            val d = x3.subtract(z3).mod(P)
            val da = d.multiply(a).mod(P)
            val cb = c.multiply(b).mod(P)
            val daPlusCb = da.add(cb).mod(P)
            val daMinusCb = da.subtract(cb).mod(P)
            x3 = daPlusCb.multiply(daPlusCb).mod(P)
            z3 = u.multiply(daMinusCb.multiply(daMinusCb).mod(P)).mod(P)
            x2 = aa.multiply(bb).mod(P)
            z2 = e.multiply(aa.add(A24.multiply(e)).mod(P)).mod(P)
        }
        if (swap != 0) {
            val tx = x2; x2 = x3; x3 = tx
            val tz = z2; z2 = z3; z3 = tz
        }
        val z2Inv = z2.modPow(P.subtract(BigInteger.TWO), P)
        val out = x2.multiply(z2Inv).mod(P)
        return encodeLittleEndian32(out)
    }

    private fun clamp(k: ByteArray): ByteArray {
        val c = k.copyOf()
        c[0] = (c[0].toInt() and 248).toByte()
        c[31] = (c[31].toInt() and 127).toByte()
        c[31] = (c[31].toInt() or 64).toByte()
        return c
    }

    private fun decodeUCoordinate(u: ByteArray): BigInteger {
        val copy = u.copyOf()
        copy[31] = (copy[31].toInt() and 127).toByte()
        val be = ByteArray(32) { copy[31 - it] }
        return BigInteger(1, be).mod(P)
    }

    private fun encodeLittleEndian32(v: BigInteger): ByteArray {
        val raw = v.toByteArray()
        val be = ByteArray(32)
        val srcOff = (raw.size - 32).coerceAtLeast(0)
        val len = raw.size - srcOff
        raw.copyInto(be, 32 - len, srcOff, raw.size)
        return ByteArray(32) { be[31 - it] }
    }
}
