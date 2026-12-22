package ai.vetro.trust

/**
 * Deterministic CBOR (RFC 8949 Section 4.2.1) encoder and strict decoder.
 * Produces byte-for-byte identical output to `core-daemon/src/trust/cbor.rs`.
 */
sealed class CborValue {
    data class UInt(val value: Long) : CborValue() {
        init { require(value >= 0) { "CBOR UInt must be non-negative" } }
    }
    data class NegInt(val value: Long) : CborValue() {
        init { require(value < 0) { "CBOR NegInt must be negative" } }
    }
    data class Bytes(val value: ByteArray) : CborValue() {
        override fun equals(other: Any?): Boolean = other is Bytes && value.contentEquals(other.value)
        override fun hashCode(): Int = value.contentHashCode()
    }
    data class Text(val value: String) : CborValue()
    data class Array(val items: List<CborValue>) : CborValue()
    data class Map(val entries: List<Pair<CborValue, CborValue>>) : CborValue()
    data class Bool(val value: Boolean) : CborValue()
    data object Null : CborValue()

    companion object {
        fun mapFromText(entries: List<Pair<String, CborValue>>): Map {
            val keyed = entries.map { (k, v) ->
                val key = Text(k)
                Triple(DeterministicCbor.encode(key), key, v)
            }.sortedWith { a, b -> compareUnsignedBytes(a.first, b.first) }
            for (i in 1 until keyed.size) {
                require(!keyed[i - 1].first.contentEquals(keyed[i].first)) { "Duplicate CBOR map key" }
            }
            return Map(keyed.map { it.second to it.third })
        }
    }
}

private fun compareUnsignedBytes(a: ByteArray, b: ByteArray): Int {
    val minLen = minOf(a.size, b.size)
    for (i in 0 until minLen) {
        val diff = (a[i].toInt() and 0xFF) - (b[i].toInt() and 0xFF)
        if (diff != 0) return diff
    }
    return a.size - b.size
}

object DeterministicCbor {
    private class ByteBuf {
        private var buf = ByteArray(128)
        private var size = 0

        fun writeByte(b: Int) {
            ensure(1)
            buf[size++] = b.toByte()
        }

        fun writeBytes(data: ByteArray) {
            ensure(data.size)
            data.copyInto(buf, size)
            size += data.size
        }

        private fun ensure(extra: Int) {
            if (size + extra <= buf.size) return
            var next = buf.size * 2
            while (next < size + extra) next *= 2
            buf = buf.copyOf(next)
        }

        fun toByteArray(): ByteArray = buf.copyOf(size)
    }

    private fun writeHead(out: ByteBuf, major: Int, value: Long) {
        val prefix = major shl 5
        when {
            value < 24L -> out.writeByte(prefix or value.toInt())
            value <= 0xFFL -> {
                out.writeByte(prefix or 24)
                out.writeByte(value.toInt())
            }
            value <= 0xFFFFL -> {
                out.writeByte(prefix or 25)
                out.writeByte((value ushr 8).toInt())
                out.writeByte(value.toInt())
            }
            value <= 0xFFFF_FFFFL -> {
                out.writeByte(prefix or 26)
                out.writeByte((value ushr 24).toInt())
                out.writeByte((value ushr 16).toInt())
                out.writeByte((value ushr 8).toInt())
                out.writeByte(value.toInt())
            }
            else -> {
                out.writeByte(prefix or 27)
                for (shift in 56 downTo 0 step 8) {
                    out.writeByte((value ushr shift).toInt())
                }
            }
        }
    }

    fun encode(value: CborValue): ByteArray {
        val out = ByteBuf()
        encodeInto(value, out)
        return out.toByteArray()
    }

    private fun encodeInto(value: CborValue, out: ByteBuf) {
        when (value) {
            is CborValue.UInt -> writeHead(out, 0, value.value)
            is CborValue.NegInt -> writeHead(out, 1, -1L - value.value)
            is CborValue.Bytes -> {
                writeHead(out, 2, value.value.size.toLong())
                out.writeBytes(value.value)
            }
            is CborValue.Text -> {
                val utf8 = value.value.encodeToByteArray()
                writeHead(out, 3, utf8.size.toLong())
                out.writeBytes(utf8)
            }
            is CborValue.Array -> {
                writeHead(out, 4, value.items.size.toLong())
                for (item in value.items) encodeInto(item, out)
            }
            is CborValue.Map -> {
                val sorted = value.entries
                    .map { (k, v) -> encode(k) to v }
                    .sortedWith { a, b -> compareUnsignedBytes(a.first, b.first) }
                writeHead(out, 5, sorted.size.toLong())
                for ((kBytes, v) in sorted) {
                    out.writeBytes(kBytes)
                    encodeInto(v, out)
                }
            }
            is CborValue.Bool -> out.writeByte(if (value.value) 0xF5 else 0xF4)
            CborValue.Null -> out.writeByte(0xF6)
        }
    }

    fun decodeStrict(bytes: ByteArray): CborValue {
        val cursor = intArrayOf(0)
        val root = decodeItem(bytes, cursor, 0)
        require(cursor[0] == bytes.size) { "Trailing bytes after CBOR root" }
        return root
    }

    private fun readExact(bytes: ByteArray, cursor: IntArray, n: Int): ByteArray {
        val pos = cursor[0]
        require(n >= 0 && pos + n <= bytes.size) { "Unexpected EOF in CBOR" }
        cursor[0] = pos + n
        return bytes.copyOfRange(pos, pos + n)
    }

    private fun readArg(bytes: ByteArray, cursor: IntArray, info: Int): Long = when {
        info in 0..23 -> info.toLong()
        info == 24 -> {
            val v = (readExact(bytes, cursor, 1)[0].toInt() and 0xFF).toLong()
            require(v >= 24L) { "Non-minimal 1-byte CBOR int" }
            v
        }
        info == 25 -> {
            val b = readExact(bytes, cursor, 2)
            val v = ((b[0].toInt() and 0xFF).toLong() shl 8) or (b[1].toInt() and 0xFF).toLong()
            require(v > 0xFFL) { "Non-minimal 2-byte CBOR int" }
            v
        }
        info == 26 -> {
            val b = readExact(bytes, cursor, 4)
            val v = ((b[0].toInt() and 0xFF).toLong() shl 24) or
                ((b[1].toInt() and 0xFF).toLong() shl 16) or
                ((b[2].toInt() and 0xFF).toLong() shl 8) or
                (b[3].toInt() and 0xFF).toLong()
            require(v > 0xFFFFL) { "Non-minimal 4-byte CBOR int" }
            v
        }
        info == 27 -> {
            val b = readExact(bytes, cursor, 8)
            var v = 0L
            for (i in 0 until 8) v = (v shl 8) or (b[i].toInt() and 0xFF).toLong()
            require(v > 0xFFFF_FFFFL && v >= 0L) { "Non-minimal or out-of-range 8-byte CBOR int" }
            v
        }
        else -> throw IllegalArgumentException("Unsupported or indefinite CBOR additional info: $info")
    }

    private fun decodeItem(bytes: ByteArray, cursor: IntArray, depth: Int): CborValue {
        require(depth <= 32) { "CBOR nesting depth exceeded" }
        val head = readExact(bytes, cursor, 1)[0].toInt() and 0xFF
        val major = head ushr 5
        val info = head and 0x1F
        return when (major) {
            0 -> CborValue.UInt(readArg(bytes, cursor, info))
            1 -> CborValue.NegInt(-1L - readArg(bytes, cursor, info))
            2 -> {
                val len = readArg(bytes, cursor, info).toInt()
                CborValue.Bytes(readExact(bytes, cursor, len))
            }
            3 -> {
                val len = readArg(bytes, cursor, info).toInt()
                val raw = readExact(bytes, cursor, len)
                CborValue.Text(raw.decodeToString(throwOnInvalidSequence = true))
            }
            4 -> {
                val len = readArg(bytes, cursor, info).toInt()
                require(len in 0..4096) { "CBOR array too large" }
                CborValue.Array(List(len) { decodeItem(bytes, cursor, depth + 1) })
            }
            5 -> {
                val len = readArg(bytes, cursor, info).toInt()
                require(len in 0..1024) { "CBOR map too large" }
                val entries = ArrayList<Pair<CborValue, CborValue>>(len)
                var prevKeyBytes: ByteArray? = null
                repeat(len) {
                    val kStart = cursor[0]
                    val k = decodeItem(bytes, cursor, depth + 1)
                    val kBytes = bytes.copyOfRange(kStart, cursor[0])
                    if (prevKeyBytes != null) {
                        require(compareUnsignedBytes(prevKeyBytes, kBytes) < 0) {
                            "CBOR map keys must be strictly sorted and unique"
                        }
                    }
                    prevKeyBytes = kBytes
                    val v = decodeItem(bytes, cursor, depth + 1)
                    entries.add(k to v)
                }
                CborValue.Map(entries)
            }
            7 -> when (info) {
                20 -> CborValue.Bool(false)
                21 -> CborValue.Bool(true)
                22 -> CborValue.Null
                else -> throw IllegalArgumentException("Unsupported CBOR simple value: $info")
            }
            else -> throw IllegalArgumentException("Unsupported CBOR major type: $major")
        }
    }
}
