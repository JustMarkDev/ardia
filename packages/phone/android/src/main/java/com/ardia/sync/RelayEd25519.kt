package com.ardia.sync

import java.math.BigInteger
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Base64

internal object RelayEd25519 {
    private val P = BigInteger.ONE.shiftLeft(255).subtract(BigInteger.valueOf(19))
    private val L = BigInteger.ONE.shiftLeft(252)
        .add(BigInteger("27742317777372353535851937790883648493"))
    private val D = BigInteger.valueOf(-121665)
        .multiply(BigInteger.valueOf(121666).modInverse(P))
        .mod(P)
    private val BY = BigInteger.valueOf(4)
        .multiply(BigInteger.valueOf(5).modInverse(P))
        .mod(P)
    private val BX = BigInteger("15112221349535400772501151409588531511454012693041857206046113283949847762202")

    private data class Point(val x: BigInteger, val y: BigInteger, val z: BigInteger, val t: BigInteger)

    private val IDENTITY = Point(BigInteger.ZERO, BigInteger.ONE, BigInteger.ONE, BigInteger.ZERO)
    private val BASE = Point(BX, BY, BigInteger.ONE, BX.multiply(BY).mod(P))

    fun generateSeed(): ByteArray = ByteArray(32).also { SecureRandom().nextBytes(it) }

    fun publicKey(seed: ByteArray): ByteArray {
        require(seed.size == 32)
        val h = sha512(seed)
        val a = clampScalar(h)
        return encodePoint(scalarMult(BASE, a))
    }

    fun sign(seed: ByteArray, message: ByteArray): ByteArray {
        require(seed.size == 32)
        val h = sha512(seed)
        val a = clampScalar(h)
        val pub = encodePoint(scalarMult(BASE, a))
        val prefix = h.copyOfRange(32, 64)
        val rHash = sha512(prefix + message)
        val r = fromLittleEndian(rHash).mod(L)
        val rEnc = encodePoint(scalarMult(BASE, r))
        val kHash = sha512(rEnc + pub + message)
        val k = fromLittleEndian(kHash).mod(L)
        val s = r.add(k.multiply(a)).mod(L)
        return rEnc + toLittleEndian32(s)
    }

    fun base64Url(bytes: ByteArray): String =
        Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)

    fun sha256Hex(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

    private fun sha512(bytes: ByteArray): ByteArray =
        MessageDigest.getInstance("SHA-512").digest(bytes)

    private fun clampScalar(hash: ByteArray): BigInteger {
        val copy = hash.copyOfRange(0, 32)
        copy[0] = (copy[0].toInt() and 248).toByte()
        copy[31] = ((copy[31].toInt() and 63) or 64).toByte()
        return fromLittleEndian(copy)
    }

    private fun fromLittleEndian(bytes: ByteArray): BigInteger {
        val rev = ByteArray(bytes.size)
        for (i in bytes.indices) rev[bytes.size - 1 - i] = bytes[i]
        return BigInteger(1, rev)
    }

    private fun toLittleEndian32(value: BigInteger): ByteArray {
        val raw = value.toByteArray()
        val out = ByteArray(32)
        var dst = 0
        for (i in raw.size - 1 downTo 0) {
            if (dst >= 32) break
            out[dst++] = raw[i]
        }
        return out
    }

    private fun add(p1: Point, p2: Point): Point {
        val a = p1.y.subtract(p1.x).multiply(p2.y.subtract(p2.x)).mod(P)
        val b = p1.y.add(p1.x).multiply(p2.y.add(p2.x)).mod(P)
        val c = p1.t.multiply(BigInteger.TWO).multiply(D).multiply(p2.t).mod(P)
        val d = p1.z.multiply(BigInteger.TWO).multiply(p2.z).mod(P)
        val e = b.subtract(a).mod(P)
        val f = d.subtract(c).mod(P)
        val g = d.add(c).mod(P)
        val h = b.add(a).mod(P)
        return Point(
            e.multiply(f).mod(P),
            g.multiply(h).mod(P),
            f.multiply(g).mod(P),
            e.multiply(h).mod(P),
        )
    }

    private fun scalarMult(point: Point, scalar: BigInteger): Point {
        var q = IDENTITY
        var p = point
        var k = scalar
        while (k > BigInteger.ZERO) {
            if (k.testBit(0)) q = add(q, p)
            p = add(p, p)
            k = k.shiftRight(1)
        }
        return q
    }

    private fun encodePoint(point: Point): ByteArray {
        val zInv = point.z.modInverse(P)
        val x = point.x.multiply(zInv).mod(P)
        val y = point.y.multiply(zInv).mod(P)
        val out = toLittleEndian32(y)
        if (x.testBit(0)) out[31] = (out[31].toInt() or 0x80).toByte()
        return out
    }
}
